use futures::stream::{self, StreamExt, TryStreamExt};
use log::warn;
use std::fs::exists;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use utils::sha1_file_blocking;

mod assets;
mod libraries;
pub mod manifest;

pub use assets::download_assets;
pub use libraries::{download_libraries, extract_lib};

pub const OFFICIAL_GAME_SOURCE: &str = "https://piston-meta.mojang.com";
pub const OFFICIAL_ASSETS_SOURCE: &str = "https://resources.download.minecraft.net";
pub const OFFICIAL_LIBRARIES_SOURCE: &str = "https://libraries.minecraft.net";
pub const OFFICIAL_FABRIC_SOURCE: &str = "https://maven.fabricmc.net";
pub const OFFICIAL_FORGE_SOURCE: &str = "https://files.minecraftforge.net";
pub const OFFICIAL_NEOFORGE_SOURCE: &str = "https://maven.neoforged.net/releases";

/// 下载源与元数据镜像配置
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorConfig {
    pub game_source: String,
    pub assets_source: String,
    pub libraries_source: String,
    pub fabric_source: String,
    pub forge_source: String,
    pub neoforge_source: String,
}

impl Default for MirrorConfig {
    fn default() -> Self {
        Self {
            game_source: OFFICIAL_GAME_SOURCE.to_string(),
            assets_source: OFFICIAL_ASSETS_SOURCE.to_string(),
            libraries_source: OFFICIAL_LIBRARIES_SOURCE.to_string(),
            fabric_source: OFFICIAL_FABRIC_SOURCE.to_string(),
            forge_source: OFFICIAL_FORGE_SOURCE.to_string(),
            neoforge_source: OFFICIAL_NEOFORGE_SOURCE.to_string(),
        }
    }
}

impl MirrorConfig {
    /// 按 `game_source` 重写 Mojang 版本清单、版本 JSON、资源索引或客户端地址
    pub fn rewrite_game_url(&self, official: &str) -> Option<String> {
        let base = self.game_source.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        for host in [
            "https://launchermeta.mojang.com",
            "https://piston-meta.mojang.com",
            "https://piston-data.mojang.com",
            "https://launcher.mojang.com",
        ] {
            if let Some(rest) = official.strip_prefix(host) {
                let candidate = format!("{base}{rest}");
                return (candidate != official).then_some(candidate);
            }
        }
        None
    }

    /// 当 Fabric 源指向 BMCLAPI 时改写 Fabric Meta API 地址
    pub fn rewrite_fabric_meta(&self, official: &str) -> Option<String> {
        let source = self.fabric_source.trim().trim_end_matches('/');
        if source.contains("bmclapi2.bangbang93.com")
            && let Some(rest) = official.strip_prefix("https://meta.fabricmc.net")
        {
            return Some(format!("https://bmclapi2.bangbang93.com/fabric-meta{rest}"));
        }
        None
    }

    /// 当 Fabric 或游戏源指向 BMCLAPI 时改写 Quilt Meta API 地址
    pub fn rewrite_quilt_meta(&self, official: &str) -> Option<String> {
        if (self.fabric_source.contains("bmclapi2.bangbang93.com")
            || self.game_source.contains("bmclapi2.bangbang93.com"))
            && let Some(rest) = official.strip_prefix("https://meta.quiltmc.org")
        {
            return Some(format!("https://bmclapi2.bangbang93.com/quilt-meta{rest}"));
        }
        None
    }

    /// 是否将 NeoForge 元数据查询路由至 BMCLAPI 列表接口
    pub fn uses_bmclapi_neoforge(&self) -> bool {
        self.neoforge_source.contains("bmclapi2.bangbang93.com")
    }
}

pub struct TaskInfo {
    pub url: String,
    pub save_path: PathBuf,
    /// 文件预期大小，来自版本清单/资源索引；仅供进度显示，未知时为`None`
    pub size: Option<u64>,
    /// 下载后的预期sha1
    pub sha1: Option<String>,
}

pub struct DownloadTask {
    pub url: String,
    pub save_path: PathBuf,
    /// 文件预期大小，来自版本清单/资源索引；仅供进度显示，未知时为`None`
    pub size: Option<u64>,
    /// 下载后的预期sha1；与`sha1_url`二选一，同时给出时以`sha1`为准
    pub sha1: Option<String>,
    /// 获取预期sha1的地址（maven风格的`<url>.sha1`），下载成功后获取、校验，
    /// 并缓存到`<save_path>.sha1`供离线校验
    pub sha1_url: Option<String>,
    pub on_finish: Option<Box<dyn Fn() + Send + Sync>>,
}

impl DownloadTask {
    pub fn new(
        url: String,
        save_path: PathBuf,
        sha1: Option<String>,
        sha1_url: Option<String>,
        on_finish: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self {
            url,
            save_path,
            size: None,
            sha1,
            sha1_url,
            on_finish,
        }
    }
}

/// 同步判断已存在的文件是否需要重新下载：文件缺失，或与预期sha1不一致时为`true`
fn needs_redownload_blocking(path: &Path, sha1: Option<&str>) -> Result<bool, DownloadError> {
    if !exists(path)? {
        return Ok(true);
    }
    let Some(sha1) = sha1 else {
        return Ok(false);
    };

    match sha1_file_blocking(path) {
        Ok(actual) if actual.eq_ignore_ascii_case(sha1) => Ok(false),
        Ok(actual) => {
            warn!(
                "sha1 mismatch for {}: expected {sha1}, got {actual}, redownloading",
                path.display()
            );
            Ok(true)
        }
        Err(e) => {
            warn!(
                "Failed to hash {}. Reason: {e}, redownloading",
                path.display()
            );
            Ok(true)
        }
    }
}

/// 已存在的文件是否需要重新下载：文件缺失，或与预期sha1不一致时为`true`
///
/// 下载器以追加方式写入文件，返回`true`时调用方必须先删除旧文件
pub async fn needs_redownload(path: &Path, sha1: Option<&str>) -> Result<bool, DownloadError> {
    let path = path.to_path_buf();
    let sha1 = sha1.map(str::to_string);
    tokio::task::spawn_blocking(move || needs_redownload_blocking(&path, sha1.as_deref()))
        .await
        .map_err(|e| DownloadError::IOError(std::io::Error::other(e)))?
}

/// 并行批量校验多个文件是否需要重新下载，保持返回顺序与输入一致
pub(crate) async fn needs_redownload_batch(
    items: Vec<(PathBuf, Option<String>)>,
) -> Result<Vec<bool>, DownloadError> {
    let limit = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 16);
    stream::iter(items)
        .map(|(path, sha1)| async move {
            tokio::task::spawn_blocking(move || needs_redownload_blocking(&path, sha1.as_deref()))
                .await
                .map_err(|e| DownloadError::IOError(std::io::Error::other(e)))?
        })
        .buffered(limit)
        .try_collect()
        .await
}

/// 删除失效的文件；文件不存在视为已删除
pub(crate) fn remove_file_if_exists(path: &Path) -> Result<(), DownloadError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// 读取下载器缓存的`<文件>.sha1`（maven格式，可能附带文件名），无效时返回`None`
pub(crate) fn read_cached_sha1(cache_path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(cache_path).ok()?;
    let token = text.split_whitespace().next()?;
    (token.len() == 40 && token.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| token.to_lowercase())
}

/// maven坐标（`group:artifact:version[:classifier][@ext]`）对应的相对路径
///
/// Fabric/Quilt/Forge 的 profile json 只给出坐标，没有 artifact 路径。
/// classifier 参与文件名（`artifact-version-classifier.jar`），不是目录。
pub(crate) fn maven_relative_path(name: &str) -> Option<PathBuf> {
    let (coords, ext) = match name.split_once('@') {
        Some((coords, ext)) => (coords, ext),
        None => (name, "jar"),
    };
    if ext.is_empty() || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }

    let parts: Vec<&str> = coords.split(':').collect();
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    // 坐标来自网络，不能让它写出库目录之外
    for part in &parts {
        if part.is_empty() || part.contains(['/', '\\']) || *part == ".." {
            return None;
        }
    }

    let mut path = PathBuf::new();
    for group in parts[0].split('.') {
        if group.is_empty() || group == ".." {
            return None;
        }
        path.push(group);
    }
    path.push(parts[1]);
    path.push(parts[2]);

    let mut file = format!("{}-{}", parts[1], parts[2]);
    if let Some(classifier) = parts.get(3) {
        file.push('-');
        file.push_str(classifier);
    }
    file.push('.');
    file.push_str(ext);
    path.push(file);
    Some(path)
}

/// 把相对路径转换为URL路径（始终使用`/`分隔）
pub(crate) fn url_path(path: &Path) -> String {
    path.iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("Invalid download metadata")]
    DataInvalid,
    #[error("Failed to deserialize download metadata: {0}")]
    DeserializeError(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    IOError(#[from] std::io::Error),
    #[error("HTTP request failed: {0}")]
    ReqwestError(#[from] reqwest::Error),
}

impl From<utils::DLError> for DownloadError {
    fn from(value: utils::DLError) -> Self {
        match value {
            utils::DLError::IOError(err) => Self::IOError(err),
            utils::DLError::ReqwestError(err) => Self::ReqwestError(err),
        }
    }
}
