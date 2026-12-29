//! 自动下载并安装兼容的 Java 运行时（Eclipse Adoptium / Azul Zulu）

use flate2::read::GzDecoder;
use frontend::java::JavaProvider;
use java::java::JavaInstallation;
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};
use tar::Archive;
use tokio::io::AsyncWriteExt;
use utils::http_client;
use zip::ZipArchive;

use crate::LauncherError;

const ADOPTIUM_API: &str = "https://api.adoptium.net";
const ZULU_API: &str = "https://api.azul.com";
const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const USER_AGENT: &str = concat!(
    "CEMCL/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/a2559fb/CEMCL)"
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaReleaseAsset {
    pub url: String,
    pub sha256: Option<String>,
    pub filename: String,
    pub version: String,
}

#[derive(Deserialize)]
struct AdoptiumEntry {
    binary: AdoptiumBinary,
    version: AdoptiumVersion,
}

#[derive(Deserialize)]
struct AdoptiumBinary {
    package: AdoptiumPackage,
}

#[derive(Deserialize)]
struct AdoptiumPackage {
    link: String,
    #[serde(default)]
    checksum: Option<String>,
    name: String,
}

#[derive(Deserialize)]
struct AdoptiumVersion {
    openjdk_version: String,
}

#[derive(Deserialize)]
struct ZuluPackage {
    download_url: String,
    #[serde(default)]
    sha256_hash: Option<String>,
    name: String,
    #[serde(default)]
    java_version: Vec<u32>,
}

/// 将最低 Java 主版本映射到推荐下载的 LTS 版本。
pub fn target_download_major(required_major: u32) -> u32 {
    if required_major <= 8 {
        8
    } else if required_major <= 17 {
        17
    } else {
        21
    }
}

pub fn current_adoptium_os_arch() -> (&'static str, &'static str) {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "mac",
        _ => "linux",
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86" => "x32",
        _ => "x64",
    };
    (os, arch)
}

pub fn current_zulu_os_arch() -> (&'static str, &'static str, &'static str) {
    let (os, ext) = match std::env::consts::OS {
        "windows" => ("windows", "zip"),
        "macos" => ("macos", "tar.gz"),
        _ => ("linux", "tar.gz"),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };
    (os, arch, ext)
}

fn i_client() -> Client {
    http_client()
}

pub async fn fetch_adoptium_asset_from(
    api_base: &str,
    major: u32,
    os: &str,
    arch: &str,
) -> Result<JavaReleaseAsset, LauncherError> {
    let base = api_base.trim_end_matches('/');
    let client = i_client();
    for image_type in ["jre", "jdk"] {
        let url = format!(
            "{base}/v3/assets/latest/{major}/hotspot?architecture={arch}&image_type={image_type}&os={os}&vendor=eclipse"
        );
        let res = client
            .get(&url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(METADATA_TIMEOUT)
            .send()
            .await?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        if !res.status().is_success() {
            return Err(LauncherError::DownloadFailed(format!(
                "Adoptium API returned HTTP {}",
                res.status()
            )));
        }
        let entries: Vec<AdoptiumEntry> = res.json().await?;
        if let Some(entry) = entries.into_iter().next() {
            return Ok(JavaReleaseAsset {
                url: entry.binary.package.link,
                sha256: entry
                    .binary
                    .package
                    .checksum
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                filename: entry.binary.package.name,
                version: entry.version.openjdk_version,
            });
        }
    }
    Err(LauncherError::DownloadFailed(format!(
        "No Adoptium Java {major} build available for {os}/{arch}"
    )))
}

pub async fn fetch_zulu_asset_from(
    api_base: &str,
    major: u32,
    os: &str,
    arch: &str,
    archive_type: &str,
) -> Result<JavaReleaseAsset, LauncherError> {
    let base = api_base.trim_end_matches('/');
    let client = i_client();
    for package_type in ["jre", "jdk"] {
        let url = format!(
            "{base}/metadata/v1/zulu/packages/?java_version={major}&os={os}&arch={arch}&archive_type={archive_type}&java_package_type={package_type}&latest=true&release_status=ga&crac_supported=false"
        );
        let res = client
            .get(&url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(METADATA_TIMEOUT)
            .send()
            .await?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        if !res.status().is_success() {
            return Err(LauncherError::DownloadFailed(format!(
                "Zulu API returned HTTP {}",
                res.status()
            )));
        }
        let entries: Vec<ZuluPackage> = res.json().await?;
        if let Some(entry) = entries.into_iter().next() {
            let version = if entry.java_version.is_empty() {
                major.to_string()
            } else {
                entry
                    .java_version
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(".")
            };
            return Ok(JavaReleaseAsset {
                url: entry.download_url,
                sha256: entry
                    .sha256_hash
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                filename: entry.name,
                version,
            });
        }
    }
    Err(LauncherError::DownloadFailed(format!(
        "No Zulu Java {major} build available for {os}/{arch}"
    )))
}

pub async fn fetch_java_asset(
    provider: JavaProvider,
    major: u32,
) -> Result<JavaReleaseAsset, LauncherError> {
    match provider {
        JavaProvider::Adoptium => {
            let (os, arch) = current_adoptium_os_arch();
            fetch_adoptium_asset_from(ADOPTIUM_API, major, os, arch).await
        }
        JavaProvider::Zulu => {
            let (os, arch, archive_type) = current_zulu_os_arch();
            fetch_zulu_asset_from(ZULU_API, major, os, arch, archive_type).await
        }
    }
}

fn i_safe_relative_path(path: &Path) -> Result<PathBuf, LauncherError> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(LauncherError::DownloadFailed(
                    "Archive contains unsafe path traversal entry".into(),
                ));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(LauncherError::DownloadFailed(
            "Empty archive entry path".into(),
        ));
    }
    Ok(clean)
}

fn i_extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), LauncherError> {
    let file = File::open(archive_path)?;
    let decoder = GzDecoder::new(file);
    let mut archive = Archive::new(decoder);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err(LauncherError::DownloadFailed(
                "Archive contains forbidden link entry".into(),
            ));
        }
        let rel = i_safe_relative_path(&entry.path()?)?;
        let target = dest.join(rel);
        if entry_type.is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry_type.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&target)?;
            io::copy(&mut entry, &mut out)?;
            out.flush()?;
            #[cfg(unix)]
            if let Ok(mode) = entry.header().mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o755));
            }
        }
    }
    Ok(())
}

fn i_extract_zip(archive_path: &Path, dest: &Path) -> Result<(), LauncherError> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| LauncherError::DownloadFailed(format!("Invalid zip archive: {e}")))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| LauncherError::DownloadFailed(format!("Invalid zip entry: {e}")))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            return Err(LauncherError::DownloadFailed(
                "Archive contains forbidden symlink entry".into(),
            ));
        }
        let raw_name = entry
            .name()
            .map_err(|e| LauncherError::DownloadFailed(format!("Invalid zip entry name: {e}")))?
            .into_owned();
        if raw_name.ends_with('/') {
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() {
                let rel = i_safe_relative_path(Path::new(trimmed))?;
                fs::create_dir_all(dest.join(rel))?;
            }
            continue;
        }
        let rel = i_safe_relative_path(Path::new(&raw_name))?;
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target)?;
        io::copy(&mut entry, &mut out)?;
        out.flush()?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o755));
        }
    }
    Ok(())
}

fn i_has_java_home(dir: &Path) -> bool {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    dir.join("release").is_file() && dir.join("bin").join(exe).is_file()
}

fn i_locate_java_home(root: &Path) -> Option<PathBuf> {
    if i_has_java_home(root) {
        return Some(root.to_path_buf());
    }
    let mac_home = root.join("Contents").join("Home");
    if i_has_java_home(&mac_home) {
        return Some(mac_home);
    }
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if i_has_java_home(&path) {
                return Some(path);
            }
            let nested_mac = path.join("Contents").join("Home");
            if i_has_java_home(&nested_mac) {
                return Some(nested_mac);
            }
        }
    }
    None
}

fn i_sanitize_dir_name(name: &str) -> String {
    let base = name
        .strip_suffix(".tar.gz")
        .or_else(|| name.strip_suffix(".tgz"))
        .or_else(|| name.strip_suffix(".zip"))
        .unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        "java-runtime".to_string()
    } else {
        trimmed.to_string()
    }
}

fn i_copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            i_copy_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = entry.metadata() {
                    let _ = fs::set_permissions(
                        &target,
                        fs::Permissions::from_mode(meta.permissions().mode() & 0o755),
                    );
                }
            }
        }
    }
    Ok(())
}

/// 下载、校验 SHA-256、安全解压并验证 `JAVA_HOME`，返回最终安装目录。
pub async fn download_and_install_java(
    asset: &JavaReleaseAsset,
    runtimes_dir: &Path,
    progress: impl Fn(f32) + Send + 'static,
) -> Result<PathBuf, LauncherError> {
    fs::create_dir_all(runtimes_dir)?;
    let temp = tempfile::Builder::new()
        .prefix(".cemcl-java-")
        .tempdir_in(runtimes_dir)?;
    let archive_name = i_sanitize_dir_name(&asset.filename);
    let lower = asset.filename.to_ascii_lowercase();
    let is_zip = lower.ends_with(".zip");
    let ext = if is_zip { "zip" } else { "tar.gz" };
    let archive_path = temp.path().join(format!("{archive_name}.{ext}"));

    let mut response = i_client()
        .get(&asset.url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(LauncherError::DownloadFailed(format!(
            "Java download returned HTTP {}",
            response.status()
        )));
    }
    let total = response.content_length().unwrap_or(0);
    let mut downloaded: u64 = 0;
    let mut last_progress = 0.0f32;
    let mut hasher = Sha256::new();
    let mut file = tokio::fs::File::create(&archive_path).await?;
    while let Some(chunk) = response.chunk().await? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if total > 0 {
            let p = ((downloaded as f32 / total as f32) * 0.8).clamp(last_progress, 0.8);
            last_progress = p;
            progress(p);
        }
    }
    file.flush().await?;
    file.sync_all().await?;
    drop(file);

    if let Some(expected) = &asset.sha256 {
        let actual: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if actual != *expected {
            let _ = fs::remove_file(&archive_path);
            return Err(LauncherError::DownloadFailed(
                "Java archive SHA-256 mismatch".into(),
            ));
        }
    }
    progress(0.85);

    let extract_dir = temp.path().join("extract");
    let target_name = i_sanitize_dir_name(&asset.filename);
    let final_root = runtimes_dir.join(&target_name);
    let installed_home = tokio::task::spawn_blocking(move || -> Result<PathBuf, LauncherError> {
        fs::create_dir_all(&extract_dir)?;
        if is_zip {
            i_extract_zip(&archive_path, &extract_dir)?;
        } else {
            i_extract_tar_gz(&archive_path, &extract_dir)?;
        }
        let located =
            i_locate_java_home(&extract_dir).ok_or(LauncherError::JavaExecutableNotFound)?;
        let relative_home = located
            .strip_prefix(&extract_dir)
            .map(Path::to_path_buf)
            .unwrap_or_default();

        if final_root.exists() {
            fs::remove_dir_all(&final_root)?;
        }
        if fs::rename(&extract_dir, &final_root).is_err() {
            i_copy_dir_recursive(&extract_dir, &final_root)?;
        }
        let java_home = if relative_home.as_os_str().is_empty() {
            final_root
        } else {
            final_root.join(relative_home)
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let java_bin = java_home.join("bin").join("java");
            if java_bin.is_file() {
                let _ = fs::set_permissions(&java_bin, fs::Permissions::from_mode(0o755));
            }
        }
        // 确保下载并解压后的目录满足启动器的 Java 校验规范
        let _ = JavaInstallation::new(java_home.clone())?;
        Ok(java_home)
    })
    .await
    .map_err(|e| LauncherError::DownloadFailed(e.to_string()))??;

    progress(1.0);
    Ok(installed_home)
}
