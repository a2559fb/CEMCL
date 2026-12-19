//! Download libraries

use log::error;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::env::consts as env;
use std::fs::{File, create_dir_all, exists};
use std::io::copy;
use std::path::{Path, PathBuf};

use utils::{append_suffix, check_rules};

use super::{
    DownloadError, DownloadTask, maven_relative_path, needs_redownload_batch, read_cached_sha1,
    remove_file_if_exists, url_path,
};

enum CandidateKind {
    Mojang {
        url: String,
        size: Option<u64>,
    },
    /// 只有 maven 坐标与仓库地址的库（Fabric/Quilt/旧版 Forge）
    Maven {
        file_url: String,
    },
}

struct Candidate {
    path: PathBuf,
    sha1: Option<String>,
    kind: CandidateKind,
}

/// 下载libraries，node: mc json["libraries"]，返回Tasks
pub async fn download_libraries(
    node: &Value,
    path: &Path,
    game_dir: &Path,
    mirror: &str,
    fabric_mirror: &str,
) -> Result<Vec<DownloadTask>, DownloadError> {
    let items = node.as_array().ok_or(DownloadError::DataInvalid)?;
    let lib_dir = path.join("libraries");
    let os = if env::OS == "macOS" { "osx" } else { env::OS };
    let natives_dir = game_dir.join(format!("natives-{os}-{}", env::ARCH));

    let mut candidates = Vec::new();
    // 同一个 jar 可能被多个 library 条目引用（如 1.12.2 的 text2speech），
    // 按最终路径去重，避免重复任务并发写同一文件
    let mut scheduled: HashSet<PathBuf> = HashSet::new();
    for item in items {
        if item["rules"].is_array() && !check_rules(&item["rules"]) {
            continue;
        }
        // Add natives for old versions
        if item["natives"][os].is_string() && item["downloads"]["classifiers"].is_object() {
            let arch = if env::ARCH.contains("64") { "64" } else { "32" };
            let key = item["natives"][os]
                .as_str()
                .ok_or(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Invaild data",
                ))?
                .replace("${arch}", arch);
            let classifier = &item["downloads"]["classifiers"][&key];
            let save_path = lib_dir.join(
                classifier["path"]
                    .as_str()
                    .ok_or(DownloadError::DataInvalid)?,
            ); // 储存位置
            let sha1 = classifier["sha1"].as_str().map(String::from);
            if scheduled.insert(save_path.clone()) {
                let url = classifier["url"]
                    .as_str()
                    .ok_or(DownloadError::DataInvalid)?
                    .replace("https://libraries.minecraft.net", mirror);
                candidates.push(Candidate {
                    path: save_path,
                    sha1,
                    kind: CandidateKind::Mojang {
                        url,
                        size: classifier["size"].as_u64(),
                    },
                });
            }
        }
        if item["downloads"]["artifact"].is_object() {
            let artifact = &item["downloads"]["artifact"];
            let save_path = lib_dir.join(
                artifact["path"]
                    .as_str()
                    .ok_or(DownloadError::DataInvalid)?,
            );
            let sha1 = artifact["sha1"].as_str().map(String::from);
            if scheduled.insert(save_path.clone()) {
                let url = artifact["url"]
                    .as_str()
                    .ok_or(DownloadError::DataInvalid)?
                    .replace("https://libraries.minecraft.net", mirror);
                candidates.push(Candidate {
                    path: save_path,
                    sha1,
                    kind: CandidateKind::Mojang {
                        url,
                        size: artifact["size"].as_u64(),
                    },
                });
            }
        } else if let Some(url) = item["url"].as_str()
            && let Some(name) = item["name"].as_str()
            && let Some(rel_path) = maven_relative_path(name)
        {
            // Fabric/Quilt/旧版 Forge 的 profile json 只给 maven 坐标与仓库，不带哈希：
            // 首次下载时从maven的<path>.sha1校验，哈希缓存在<jar>.sha1，之后离线校验
            let local_path = lib_dir.join(&rel_path);
            let cached_sha1 = read_cached_sha1(&append_suffix(&local_path, ".sha1"));
            if scheduled.insert(local_path.clone()) {
                let file_url = if url == "https://maven.fabricmc.net/" {
                    format!("{fabric_mirror}/{}", url_path(&rel_path))
                } else {
                    format!("{}/{}", url.trim_end_matches('/'), url_path(&rel_path))
                };
                candidates.push(Candidate {
                    path: local_path,
                    sha1: cached_sha1,
                    kind: CandidateKind::Maven { file_url },
                });
            }
        }
    }

    let checks = needs_redownload_batch(
        candidates
            .iter()
            .map(|c| (c.path.clone(), c.sha1.clone()))
            .collect(),
    )
    .await?;

    let mut tasks = Vec::new();
    let mut to_extract = Vec::new();
    for (candidate, needs) in candidates.into_iter().zip(checks) {
        match candidate.kind {
            CandidateKind::Mojang { url, size } => {
                if needs {
                    remove_file_if_exists(&candidate.path)?;
                    if let Some(dir) = candidate.path.parent() {
                        create_dir_all(dir)?;
                    }
                    let natives_dir_clone = natives_dir.clone();
                    let save_path = candidate.path;
                    let extract_path = save_path.clone();
                    tasks.push(DownloadTask {
                        url,
                        save_path,
                        size,
                        sha1: candidate.sha1,
                        sha1_url: None,
                        on_finish: Some(Box::new(move || {
                            extract_lib_logged(&natives_dir_clone, &extract_path);
                        })),
                    });
                } else {
                    to_extract.push(candidate.path);
                }
            }
            CandidateKind::Maven { file_url } => {
                if needs {
                    remove_file_if_exists(&candidate.path)?;
                    if let Some(dir) = candidate.path.parent() {
                        create_dir_all(dir)?;
                    }
                    let sha1_url = format!("{file_url}.sha1");
                    tasks.push(DownloadTask::new(
                        file_url,
                        candidate.path,
                        None,
                        Some(sha1_url),
                        None,
                    ));
                }
            }
        }
    }

    if !to_extract.is_empty() {
        tokio::task::spawn_blocking(move || {
            for p in &to_extract {
                extract_lib_logged(&natives_dir, p);
            }
        })
        .await
        .map_err(|e| DownloadError::IOError(std::io::Error::other(e)))?;
    }

    Ok(tasks)
}

/// 解压出natives，失败时记录日志（不阻断启动）
fn extract_lib_logged(natives_dir: &Path, local_path: &Path) {
    if let Err(e) = extract_lib(natives_dir, local_path) {
        error!(
            "Failed to extract natives from {}. Reason: {e}.",
            local_path.display()
        );
    }
}

/// 本地库的平台匹配度：`(架构匹配度, 是否匹配本机系统)`，越大越优先。
/// 返回`None`表示该文件属于其它平台。
///
/// 同名文件在整合jar中常有多个平台/架构的版本（如jna、lz4-java），
/// 需要挑出与本机匹配的那个，否则可能把其它架构的库放进natives目录。
fn native_score(name: &str) -> Option<(u8, bool)> {
    // (平台, 关键字)，长关键字在前，避免"x86"抢到"x86-64"
    const OS: &[(&str, &[&str])] = &[
        ("windows", &["win32", "windows"]),
        ("macos", &["darwin", "macos", "osx"]),
        ("linux", &["linux"]),
        ("freebsd", &["freebsd"]),
        ("openbsd", &["openbsd"]),
        ("dragonflybsd", &["dragonflybsd"]),
        ("sunos", &["sunos"]),
    ];
    // 本机架构：2 = 完全相同，1 = 同族或未标明
    let (exact, family): (&[&str], &[&str]) = match env::ARCH {
        "x86_64" => (
            &["x8664", "amd64", "x64"],
            &["x86", "i386", "i586", "i686", "x32"],
        ),
        "x86" => (
            &["x86", "i386", "i586", "i686", "x32"],
            &["x8664", "amd64", "x64"],
        ),
        "aarch64" => (&["aarch64", "arm64"], &["arm", "armel", "armv7"]),
        "arm" => (&["arm", "armel", "armv7"], &["aarch64", "arm64"]),
        "riscv64" => (&["riscv64"], &[]),
        "powerpc64" => (&["ppc64", "ppc64le", "powerpc64"], &["ppc"]),
        "s390x" => (&["s390x"], &[]),
        "loongarch64" => (&["loongarch64"], &[]),
        "mips64el" => (&["mips64el"], &["mips"]),
        _ => (&[], &[]),
    };
    // 其它架构的关键字
    const OTHER_ARCH: &[&str] = &[
        "x8664",
        "amd64",
        "x64",
        "x86",
        "i386",
        "i586",
        "i686",
        "x32",
        "aarch64",
        "arm64",
        "arm",
        "armel",
        "armv7",
        "riscv64",
        "ppc64",
        "ppc64le",
        "powerpc64",
        "ppc",
        "s390x",
        "loongarch64",
        "mips64el",
        "mips",
        "sparc",
        "sparcv9",
        "ia64",
    ];

    let compact: String = name
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.'))
        .collect();

    let mut os_matched = false;
    for (platform, keys) in OS {
        if keys.iter().any(|k| compact.contains(k)) {
            if *platform == env::OS {
                os_matched = true;
            } else {
                return None;
            }
        }
    }

    let arch = if exact.iter().any(|k| compact.contains(k)) {
        2
    } else if family.iter().any(|k| compact.contains(k)) {
        1
    } else if OTHER_ARCH.iter().any(|k| compact.contains(k)) {
        return None;
    } else {
        1
    };

    Some((arch, os_matched))
}

/// 解压出natives
///
/// 只从jar中读出需要的本地库（`.dll`/`.dylib`/`.so`），目标文件已存在时跳过，
/// 同名文件有多个平台/架构版本时取与本机最匹配的一个。
/// 不再把整个jar解压到临时目录（旧实现每次启动都要在临时目录写/删上万个文件）。
pub fn extract_lib(natives_dir: &Path, local_path: &Path) -> Result<(), DownloadError> {
    let mut zip = zip::ZipArchive::new(File::open(local_path)?).map_err(std::io::Error::from)?;

    // 文件名 -> ((架构匹配度, 系统是否匹配), 条目下标)
    let mut selected: HashMap<String, ((u8, bool), usize)> = HashMap::new();
    for (i, name) in zip.file_names().enumerate() {
        let name = name.map_err(std::io::Error::from)?;
        let name = name.as_ref();
        // 只读中央目录即可，目录条目以 / 结尾，不会匹配 .dll/.dylib/.so
        if !(name.ends_with(".dll") || name.ends_with(".dylib") || name.ends_with(".so")) {
            continue;
        }
        let Some(score) = native_score(name) else {
            continue;
        };

        let file_name = Path::new(name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let best = selected.entry(file_name).or_insert((score, i));
        if score > best.0 {
            *best = (score, i);
        }
    }
    if selected.is_empty() {
        return Ok(());
    }

    create_dir_all(natives_dir)?;
    for (file_name, (_, i)) in selected {
        let target_path = natives_dir.join(&file_name);
        if exists(&target_path)? {
            continue;
        }

        let mut entry = zip.by_index(i).map_err(std::io::Error::from)?;
        let mut target = File::create(&target_path)?;
        copy(&mut entry, &mut target)?;
        // 保留jar中记录的可执行权限
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target_path, std::fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}
