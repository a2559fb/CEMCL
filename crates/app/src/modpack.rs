//! 整合包自动安装：解析 Modrinth `.mrpack` 与 CurseForge `.zip`，安全释放覆盖文件并构造下载任务。

use downloader::task::TaskInfo;
use mc::MCInstallation;
use reqwest::Url;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};
use zip::ZipArchive;

use crate::{LauncherError, resources::encode_path_segment};

const MAX_OVERRIDE_FILE_BYTES: u64 = 512 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const USER_AGENT: &str = concat!(
    "CEMCL/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/a2559fb/CEMCL)"
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModpackFormat {
    Modrinth,
    CurseForge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModpackLoader {
    Vanilla,
    Fabric(String),
    Quilt(String),
    Forge(String),
    NeoForge(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModpackDownload {
    pub rel_path: PathBuf,
    pub urls: Vec<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurseForgePackFile {
    pub project_id: u64,
    pub file_id: u64,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModpackManifest {
    pub format: ModpackFormat,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub mc_version: String,
    pub loader: ModpackLoader,
    pub overrides_dir: String,
    pub downloads: Vec<ModpackDownload>,
    pub cf_files: Vec<CurseForgePackFile>,
}

/// 校验并规范化归档内相对路径，拒绝空路径、控制字符、绝对路径、`..` 与盘符前缀。
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, LauncherError> {
    if raw.is_empty()
        || raw.starts_with(['/', '\\'])
        || raw.chars().any(char::is_control)
        || raw.contains(':')
    {
        return Err(LauncherError::Mod(format!("Unsafe modpack path: {raw:?}")));
    }
    let normalized = raw.replace('\\', "/");
    let mut clean = PathBuf::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(LauncherError::Mod(format!("Unsafe modpack path: {raw:?}")));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(LauncherError::Mod(format!("Empty modpack path: {raw:?}")));
    }
    Ok(clean)
}

/// 将整合包名称转换为合法且安全的隔离实例名。
pub fn sanitize_instance_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .chars()
        .take(64)
        .collect::<String>()
        .trim_end_matches(|c: char| c.is_whitespace() || c == '.')
        .to_owned();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("Default")
        || trimmed == "默认"
        || !MCInstallation::valid_id(&trimmed)
    {
        "Modpack".to_owned()
    } else {
        trimmed
    }
}

#[derive(Deserialize)]
struct MrIndex {
    name: String,
    #[serde(rename = "versionId", default)]
    version_id: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    files: Vec<MrFile>,
    #[serde(default)]
    dependencies: HashMap<String, String>,
}

#[derive(Deserialize)]
struct MrEnv {
    #[serde(default)]
    client: String,
}

#[derive(Deserialize)]
struct MrHashes {
    #[serde(default)]
    sha1: Option<String>,
}

#[derive(Deserialize)]
struct MrFile {
    path: String,
    #[serde(default)]
    hashes: Option<MrHashes>,
    #[serde(default)]
    env: Option<MrEnv>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(rename = "fileSize", default)]
    file_size: Option<u64>,
}

#[derive(Deserialize)]
struct CfManifest {
    name: String,
    #[serde(default)]
    version: String,
    minecraft: CfMinecraft,
    #[serde(default)]
    files: Vec<CfManifestFile>,
    #[serde(default = "default_overrides")]
    overrides: String,
}

fn default_overrides() -> String {
    "overrides".to_owned()
}

#[derive(Deserialize)]
struct CfMinecraft {
    version: String,
    #[serde(rename = "modLoaders", default)]
    mod_loaders: Vec<CfModLoader>,
}

#[derive(Deserialize)]
struct CfModLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Deserialize)]
struct CfManifestFile {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
    #[serde(default = "default_true")]
    required: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct CfFilesBatchResponse {
    data: Vec<CfResolvedFile>,
}

#[derive(Deserialize)]
struct CfHash {
    #[serde(default)]
    algo: u64,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct CfResolvedFile {
    id: u64,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "downloadUrl", default)]
    download_url: Option<String>,
    #[serde(rename = "fileLength", default)]
    file_length: Option<u64>,
    #[serde(default)]
    hashes: Vec<CfHash>,
}

fn valid_http_url(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

fn read_zip_text(
    archive: &mut ZipArchive<File>,
    target: &str,
) -> Result<Option<String>, LauncherError> {
    let mut entry = match archive.by_name(target) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(LauncherError::Mod(e.to_string())),
    };
    if entry.size() > 16 * 1024 * 1024 {
        return Err(LauncherError::Mod(format!(
            "Modpack manifest too large: {target}"
        )));
    }
    let mut text = String::new();
    entry
        .by_ref()
        .take(16 * 1024 * 1024)
        .read_to_string(&mut text)?;
    Ok(Some(text))
}

/// 解析 Modrinth `.mrpack` 或 CurseForge `.zip` 整合包清单。
pub fn parse_modpack(archive_path: &Path) -> Result<ModpackManifest, LauncherError> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file).map_err(|e| LauncherError::Mod(e.to_string()))?;

    if let Some(text) = read_zip_text(&mut archive, "modrinth.index.json")? {
        let index: MrIndex = serde_json::from_str(&text)?;
        let mc_version = index
            .dependencies
            .get("minecraft")
            .filter(|s| !s.is_empty())
            .cloned()
            .ok_or_else(|| LauncherError::Mod("Modpack is missing Minecraft version".into()))?;
        let loader = if let Some(v) = index.dependencies.get("fabric-loader") {
            ModpackLoader::Fabric(v.clone())
        } else if let Some(v) = index.dependencies.get("quilt-loader") {
            ModpackLoader::Quilt(v.clone())
        } else if let Some(v) = index.dependencies.get("neoforge") {
            ModpackLoader::NeoForge(v.clone())
        } else if let Some(v) = index.dependencies.get("forge") {
            ModpackLoader::Forge(v.clone())
        } else {
            ModpackLoader::Vanilla
        };

        let mut downloads = Vec::with_capacity(index.files.len());
        for entry in index.files {
            if entry
                .env
                .as_ref()
                .is_some_and(|env| env.client == "unsupported")
            {
                continue;
            }
            let rel_path = sanitize_relative_path(&entry.path)?;
            let urls: Vec<String> = entry
                .downloads
                .into_iter()
                .filter(|u| valid_http_url(u))
                .collect();
            if urls.is_empty() {
                return Err(LauncherError::Mod(format!(
                    "Modpack file has no valid download URL: {}",
                    entry.path
                )));
            }
            let sha1 = entry.hashes.and_then(|h| h.sha1).filter(|s| !s.is_empty());
            downloads.push(ModpackDownload {
                rel_path,
                urls,
                sha1,
                size: entry.file_size,
            });
        }

        return Ok(ModpackManifest {
            format: ModpackFormat::Modrinth,
            name: index.name,
            version: index.version_id,
            summary: index.summary,
            mc_version,
            loader,
            overrides_dir: "overrides".to_owned(),
            downloads,
            cf_files: Vec::new(),
        });
    }

    if let Some(text) = read_zip_text(&mut archive, "manifest.json")? {
        let manifest: CfManifest = serde_json::from_str(&text)?;
        if manifest.minecraft.version.is_empty() {
            return Err(LauncherError::Mod(
                "CurseForge modpack is missing Minecraft version".into(),
            ));
        }
        let primary_loader = manifest
            .minecraft
            .mod_loaders
            .iter()
            .find(|l| l.primary)
            .or_else(|| manifest.minecraft.mod_loaders.first());
        let loader = match primary_loader.map(|l| l.id.as_str()) {
            Some(id) if id.starts_with("fabric-") => {
                ModpackLoader::Fabric(id.trim_start_matches("fabric-").to_owned())
            }
            Some(id) if id.starts_with("quilt-") => {
                ModpackLoader::Quilt(id.trim_start_matches("quilt-").to_owned())
            }
            Some(id) if id.starts_with("neoforge-") => {
                ModpackLoader::NeoForge(id.trim_start_matches("neoforge-").to_owned())
            }
            Some(id) if id.starts_with("forge-") => {
                ModpackLoader::Forge(id.trim_start_matches("forge-").to_owned())
            }
            Some(id) if !id.is_empty() => {
                return Err(LauncherError::Mod(format!(
                    "Unsupported CurseForge mod loader: {id}"
                )));
            }
            _ => ModpackLoader::Vanilla,
        };
        let overrides_raw = manifest.overrides.trim().trim_matches('/');
        let overrides_dir = if overrides_raw.is_empty() {
            "overrides".to_owned()
        } else {
            let sanitized = sanitize_relative_path(overrides_raw)?;
            sanitized.to_string_lossy().replace('\\', "/")
        };
        let cf_files = manifest
            .files
            .into_iter()
            .filter(|f| f.required)
            .map(|f| CurseForgePackFile {
                project_id: f.project_id,
                file_id: f.file_id,
                required: f.required,
            })
            .collect();

        return Ok(ModpackManifest {
            format: ModpackFormat::CurseForge,
            name: manifest.name,
            version: manifest.version,
            summary: String::new(),
            mc_version: manifest.minecraft.version,
            loader,
            overrides_dir,
            downloads: Vec::new(),
            cf_files,
        });
    }

    Err(LauncherError::Mod(
        "Archive is neither a valid .mrpack nor a CurseForge modpack".into(),
    ))
}

fn ensure_safe_parent(dest_dir: &Path, rel: &Path) -> Result<PathBuf, LauncherError> {
    let mut cur = dest_dir.to_path_buf();
    let mut components = rel.components().peekable();
    while let Some(comp) = components.next() {
        cur.push(comp);
        if components.peek().is_some() {
            if let Ok(meta) = fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(LauncherError::Mod(format!(
                        "Unsafe target parent directory: {}",
                        cur.display()
                    )));
                }
            } else {
                fs::create_dir(&cur)?;
            }
        } else if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(LauncherError::Mod(format!(
                "Refusing to overwrite symlink: {}",
                cur.display()
            )));
        }
    }
    Ok(cur)
}

fn extract_prefix(
    archive: &mut ZipArchive<File>,
    prefix: &str,
    dest_dir: &Path,
) -> Result<usize, LauncherError> {
    let mut count = 0usize;
    let total = archive.len();
    for i in 0..total {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| LauncherError::Mod(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| LauncherError::Mod(e.to_string()))?
            .into_owned();
        if name.ends_with('/') {
            continue;
        }
        let normalized = name.replace('\\', "/");
        let Some(stripped) = normalized.strip_prefix(prefix) else {
            continue;
        };
        if stripped.is_empty() {
            continue;
        }
        // 跳过符号链接条目
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            continue;
        }
        let rel = sanitize_relative_path(stripped)?;
        if entry.size() > MAX_OVERRIDE_FILE_BYTES {
            return Err(LauncherError::Mod(format!(
                "Override file exceeds size limit: {stripped}"
            )));
        }
        let target = ensure_safe_parent(dest_dir, &rel)?;
        let mut out = File::create(&target)?;
        let mut buf = [0u8; 65536];
        let mut written = 0u64;
        loop {
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > MAX_OVERRIDE_FILE_BYTES {
                drop(out);
                let _ = fs::remove_file(&target);
                return Err(LauncherError::Mod(format!(
                    "Override file exceeds size limit: {stripped}"
                )));
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        count += 1;
    }
    Ok(count)
}

/// 将 `{overrides_dir}/` 与 `client-overrides/` 安全释放到目标实例目录（后者覆盖前者）。
pub fn extract_overrides(
    archive_path: &Path,
    overrides_dir: &str,
    dest_dir: &Path,
) -> Result<usize, LauncherError> {
    fs::create_dir_all(dest_dir)?;
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file).map_err(|e| LauncherError::Mod(e.to_string()))?;
    let trimmed = overrides_dir.trim().trim_matches('/');
    let mut extracted = 0usize;
    if !trimmed.is_empty() {
        let prefix = format!(
            "{}/",
            sanitize_relative_path(trimmed)?
                .to_string_lossy()
                .replace('\\', "/")
        );
        extracted += extract_prefix(&mut archive, &prefix, dest_dir)?;
    }
    extracted += extract_prefix(&mut archive, "client-overrides/", dest_dir)?;
    Ok(extracted)
}

/// 批量解析 CurseForge 整合包清单中的文件下载地址（缺失 `downloadUrl` 时回退 MCIM 文件 CDN）。
pub async fn resolve_curseforge_files(
    api_base: &str,
    files: &[CurseForgePackFile],
) -> Result<Vec<ModpackDownload>, LauncherError> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let client = if api_base.starts_with("http://127.0.0.1") {
        reqwest::Client::builder().no_proxy().build()?
    } else {
        utils::http_client()
    };
    let mut resolved = Vec::with_capacity(files.len());
    for chunk in files.chunks(50) {
        let ids: Vec<u64> = chunk.iter().map(|f| f.file_id).collect();
        let response = client
            .post(format!("{api_base}/curseforge/v1/mods/files"))
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(REQUEST_TIMEOUT)
            .json(&json!({ "fileIds": ids }))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(LauncherError::ClientError(status.to_string()));
        }
        let body: CfFilesBatchResponse = response.json().await?;
        for item in body.data {
            let safe_name = sanitize_relative_path(&item.file_name)?;
            if safe_name.components().count() != 1 {
                return Err(LauncherError::Mod(format!(
                    "Unsafe CurseForge mod filename: {}",
                    item.file_name
                )));
            }
            let cdn_url = format!(
                "{api_base}/files/{}/{}/{}",
                item.id / 1000,
                item.id % 1000,
                encode_path_segment(&item.file_name)
            );
            let mut urls = Vec::with_capacity(2);
            if let Some(url) = item.download_url.filter(|s| valid_http_url(s)) {
                urls.push(url);
            }
            urls.push(cdn_url);
            let sha1 = item
                .hashes
                .into_iter()
                .find(|h| h.algo == 1 && !h.value.is_empty())
                .map(|h| h.value);
            resolved.push(ModpackDownload {
                rel_path: PathBuf::from("mods").join(safe_name),
                urls,
                sha1,
                size: item.file_length,
            });
        }
    }
    Ok(resolved)
}

/// 将解析出的整合包文件列表转化为下载任务，自动填充主 URL、回退 URL、SHA-1 与大小。
pub fn build_modpack_tasks(
    dest_dir: &Path,
    downloads: &[ModpackDownload],
) -> Result<Vec<TaskInfo>, LauncherError> {
    let mut tasks = Vec::with_capacity(downloads.len());
    for entry in downloads {
        let rel_str = entry.rel_path.to_string_lossy();
        let rel = sanitize_relative_path(&rel_str)?;
        if entry.urls.is_empty() {
            return Err(LauncherError::Mod(format!(
                "Missing download URL for {rel_str}"
            )));
        }
        let save_path = ensure_safe_parent(dest_dir, &rel)?;
        let mut task = TaskInfo::new(
            entry.urls[0].clone(),
            save_path,
            entry.sha1.clone(),
            None,
            None,
            None,
            None,
            None,
        );
        task.fallback_url = entry.urls.get(1).cloned();
        task.expected_size = entry.size;
        tasks.push(task);
    }
    Ok(tasks)
}
