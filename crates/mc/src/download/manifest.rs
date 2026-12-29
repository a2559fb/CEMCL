//! Get Manifests

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::Value;
use std::fs::{File, create_dir_all, write};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;
use utils::{download, http_client};

use crate::{
    MCType,
    download::{DownloadError, TaskInfo, needs_redownload, remove_file_if_exists},
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct MCDL {
    pub game_type: MCType,
    pub url: String,
    pub version: String,
    /// 版本json的sha1（来自版本清单）
    pub sha1: Option<String>,
}

#[derive(Clone)]
pub struct Fabric {
    pub loader_version: String,
    pub intermediary_version: String,
}

#[derive(Clone)]
pub struct Forge {
    pub version: String,
    pub branch: String,
    pub modified: String,
}

#[derive(Deserialize)]
struct VersionObj {
    version: String,
}

#[derive(Deserialize)]
struct QuiltApiItem {
    loader: VersionObj,
}

#[derive(Deserialize)]
struct FabricApiItem {
    loader: VersionObj,
    intermediary: VersionObj,
}

#[derive(Deserialize)]
struct ForgeApiItem {
    version: String,
    #[serde(default)]
    branch: Option<String>,
    modified: String,
}

#[derive(Deserialize)]
struct NeoForgeApiResponse {
    versions: Vec<String>,
}

#[derive(Deserialize)]
struct VersionManifestItem {
    id: String,
    #[serde(rename = "type")]
    game_type: String,
    url: String,
    #[serde(default)]
    sha1: Option<String>,
}

#[derive(Deserialize)]
struct VersionManifestResponse {
    versions: Vec<VersionManifestItem>,
}

#[derive(Deserialize)]
struct ProfileValidation {
    id: Option<String>,
    #[serde(rename = "inheritsFrom")]
    inherits_from: Option<String>,
    #[serde(rename = "mainClass")]
    main_class: Option<String>,
    libraries: Option<Vec<IgnoredAny>>,
}

#[derive(Deserialize)]
struct InstalledProfileMeta {
    #[serde(rename = "inheritsFrom")]
    inherits_from: Option<String>,
    #[serde(rename = "mainClass")]
    main_class: Option<String>,
}

fn mc_type(s: &str) -> Option<MCType> {
    match s {
        "release" => Some(MCType::Release),
        "snapshot" => Some(MCType::Snapshot),
        "old_alpha" => Some(MCType::OldAlpha),
        "old_beta" => Some(MCType::OldBeta),
        _ => None,
    }
}

/// Quilt Loader 元数据地址
const QUILT_META: &str = "https://meta.quiltmc.org/v3/versions/loader";
/// NeoForge 版本查询地址（版本 API 只有官方 Maven 提供）
const NEOFORGE_VERSIONS: &str =
    "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged";

fn version_token(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-+_".contains(&c))
}

#[derive(Deserialize)]
struct BmclapiNeoForgeItem {
    version: String,
}

async fn get_bytes_with_fallback(
    mirror_url: Option<String>,
    official_url: &str,
) -> Result<Vec<u8>, DownloadError> {
    if let Some(mirror) = mirror_url
        && mirror != official_url
    {
        match http_client()
            .get(&mirror)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
        {
            Ok(res) if res.status().is_success() => match res.bytes().await {
                Ok(bytes) => return Ok(bytes.to_vec()),
                Err(e) => {
                    log::warn!(
                        "Failed to read mirrored metadata ({}), falling back to official source",
                        e.without_url()
                    );
                }
            },
            Ok(res) => {
                log::warn!(
                    "Mirrored metadata returned HTTP {}, falling back to official source",
                    res.status()
                );
            }
            Err(e) => {
                log::warn!(
                    "Mirrored metadata request failed ({}), falling back to official source",
                    e.without_url()
                );
            }
        }
    }
    Ok(http_client()
        .get(official_url)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?
        .to_vec())
}

async fn get_text_with_fallback(
    mirror_url: Option<String>,
    official_url: &str,
) -> Result<String, DownloadError> {
    let bytes = get_bytes_with_fallback(mirror_url, official_url).await?;
    String::from_utf8(bytes).map_err(|_| DownloadError::DataInvalid)
}

/// Quilt 元数据中的 loader 版本列表（保持服务端顺序，不能按字符串排序）
pub fn quilt_versions(data: &Value) -> Result<Vec<String>, DownloadError> {
    let mut versions = Vec::new();
    for item in data.as_array().ok_or(DownloadError::DataInvalid)? {
        let version = item["loader"]["version"]
            .as_str()
            .filter(|v| version_token(v))
            .ok_or(DownloadError::DataInvalid)?;
        versions.push(version.to_owned());
    }
    Ok(versions)
}

pub async fn list_quilt(mc: &str) -> Result<Vec<String>, DownloadError> {
    list_quilt_with_mirrors(mc, &super::MirrorConfig::default()).await
}

pub async fn list_quilt_with_mirrors(
    mc: &str,
    mirrors: &super::MirrorConfig,
) -> Result<Vec<String>, DownloadError> {
    if !version_token(mc) {
        return Err(DownloadError::DataInvalid);
    }
    let official_url = format!("{QUILT_META}/{mc}");
    if let Some(mirror_url) = mirrors.rewrite_quilt_meta(&official_url) {
        match http_client()
            .get(&mirror_url)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status() == reqwest::StatusCode::NOT_FOUND => {
                return Ok(Vec::new());
            }
            Ok(response) if response.status().is_success() => {
                if let Ok(items) = response.json::<Vec<QuiltApiItem>>().await {
                    let mut versions = Vec::with_capacity(items.len());
                    for item in items {
                        if !version_token(&item.loader.version) {
                            return Err(DownloadError::DataInvalid);
                        }
                        versions.push(item.loader.version);
                    }
                    return Ok(versions);
                }
                log::warn!("Mirrored Quilt metadata was invalid, falling back to official source");
            }
            Ok(response) => {
                log::warn!(
                    "Mirrored Quilt metadata returned HTTP {}, falling back to official source",
                    response.status()
                );
            }
            Err(e) => {
                log::warn!(
                    "Mirrored Quilt metadata request failed ({}), falling back to official source",
                    e.without_url()
                );
            }
        }
    }
    let response = http_client()
        .get(official_url)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        // 该原版版本没有 Quilt 支持
        return Ok(Vec::new());
    }
    let items: Vec<QuiltApiItem> = response.error_for_status()?.json().await?;
    let mut versions = Vec::with_capacity(items.len());
    for item in items {
        if !version_token(&item.loader.version) {
            return Err(DownloadError::DataInvalid);
        }
        versions.push(item.loader.version);
    }
    Ok(versions)
}

pub fn validate_profile(data: &[u8], id: &str, mc: &str) -> Result<(), DownloadError> {
    let profile: ProfileValidation = serde_json::from_slice(data)?;
    if profile.id.as_deref() != Some(id)
        || profile.inherits_from.as_deref() != Some(mc)
        || profile.main_class.as_deref().is_none_or(str::is_empty)
        || profile.libraries.is_none()
    {
        return Err(DownloadError::DataInvalid);
    }
    Ok(())
}

pub async fn download_quilt(root: &Path, mc: &str, loader: &str) -> Result<String, DownloadError> {
    download_quilt_with_mirrors(root, mc, loader, &super::MirrorConfig::default()).await
}

pub async fn download_quilt_with_mirrors(
    root: &Path,
    mc: &str,
    loader: &str,
    mirrors: &super::MirrorConfig,
) -> Result<String, DownloadError> {
    if !version_token(loader) || !version_token(mc) {
        return Err(DownloadError::DataInvalid);
    }
    let id = format!("quilt-loader-{loader}-{mc}");
    let official_url = format!("{QUILT_META}/{mc}/{loader}/profile/json");
    let mirror_url = mirrors.rewrite_quilt_meta(&official_url);
    i_download_profile(root, mc, &id, mirror_url, &official_url).await?;
    Ok(id)
}

async fn i_download_profile(
    root: &Path,
    mc: &str,
    id: &str,
    mirror_url: Option<String>,
    official_url: &str,
) -> Result<(), DownloadError> {
    let dir = root.join("versions").join(id);
    let path = dir.join(format!("{id}.json"));
    if path.try_exists()? {
        validate_profile(&std::fs::read(path)?, id, mc)?;
    } else {
        let data = get_bytes_with_fallback(mirror_url, official_url).await?;
        validate_profile(&data, id, mc)?;
        create_dir_all(&dir)?;
        write(path, data)?;
    }
    Ok(())
}

// 1.20.1 沿用 Forge 坐标；1.21 对应 21.0.x，26.1 对应 26.1.0.x。
fn neoforge_prefix(mc: &str) -> Option<String> {
    if mc == "1.20.1" {
        return Some("1.20.1-".into());
    }
    let mut parts = mc.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    match major {
        1 if (minor, patch) >= (20, 2) => Some(format!("{minor}.{patch}.")),
        26.. => Some(format!("{major}.{minor}.{patch}.")),
        _ => None,
    }
}

fn neo_artifact(mc: &str) -> &'static str {
    if mc == "1.20.1" { "forge" } else { "neoforge" }
}

pub fn neoforge_versions(mc: &str, data: &Value) -> Result<Vec<String>, DownloadError> {
    let Some(prefix) = neoforge_prefix(mc) else {
        return Ok(Vec::new());
    };
    let mut versions = Vec::new();
    for item in data["versions"]
        .as_array()
        .ok_or(DownloadError::DataInvalid)?
    {
        let version = item.as_str().ok_or(DownloadError::DataInvalid)?;
        if version.starts_with(&prefix) && version_token(version) {
            versions.push(version.to_owned());
        }
    }
    // Maven API 按版本升序返回，不能按字符串比较 9 和 10。
    versions.reverse();
    Ok(versions)
}

pub async fn list_neoforge(mc: &str) -> Result<Vec<String>, DownloadError> {
    list_neoforge_with_mirrors(mc, &super::MirrorConfig::default()).await
}

pub async fn list_neoforge_with_mirrors(
    mc: &str,
    mirrors: &super::MirrorConfig,
) -> Result<Vec<String>, DownloadError> {
    let Some(prefix) = neoforge_prefix(mc) else {
        return Ok(Vec::new());
    };
    if mirrors.uses_bmclapi_neoforge() {
        let bmcl_url = format!("https://bmclapi2.bangbang93.com/neoforge/list/{mc}");
        match http_client()
            .get(&bmcl_url)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
        {
            Ok(res) if res.status().is_success() => {
                if let Ok(items) = res.json::<Vec<BmclapiNeoForgeItem>>().await {
                    let mut versions: Vec<String> = items
                        .into_iter()
                        .map(|i| i.version)
                        .filter(|v| v.starts_with(&prefix) && version_token(v))
                        .collect();
                    if !versions.is_empty() {
                        versions.reverse();
                        return Ok(versions);
                    }
                }
                log::warn!(
                    "BMCLAPI NeoForge list was invalid or empty, falling back to official source"
                );
            }
            Ok(res) => {
                log::warn!(
                    "BMCLAPI NeoForge list returned HTTP {}, falling back to official source",
                    res.status()
                );
            }
            Err(e) => {
                log::warn!(
                    "BMCLAPI NeoForge list request failed ({}), falling back to official source",
                    e.without_url()
                );
            }
        }
    }
    let artifact = neo_artifact(mc);
    let data: NeoForgeApiResponse = http_client()
        .get(format!("{NEOFORGE_VERSIONS}/{artifact}"))
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut versions: Vec<String> = data
        .versions
        .into_iter()
        .filter(|v| v.starts_with(&prefix) && version_token(v))
        .collect();
    versions.reverse();
    Ok(versions)
}

/// NeoForge 安装器任务；返回安装器写完后的版本 id，以及下载任务。
/// 安装器地址使用 `{neoforge_source}`（Maven 仓库根），默认值由 config 提供。
pub fn neoforge_installer(mc: &str, version: &str) -> Result<(String, TaskInfo), DownloadError> {
    let prefix = neoforge_prefix(mc).ok_or(DownloadError::DataInvalid)?;
    let id = if mc == "1.20.1" {
        let build = version
            .strip_prefix(&prefix)
            .filter(|build| version_token(build))
            .ok_or(DownloadError::DataInvalid)?;
        format!("{mc}-forge-{build}")
    } else {
        if !version.starts_with(&prefix) || !version_token(version) {
            return Err(DownloadError::DataInvalid);
        }
        format!("neoforge-{version}")
    };
    let artifact = neo_artifact(mc);
    let task = TaskInfo {
        url: format!(
            "{{neoforge_source}}/net/neoforged/{artifact}/{version}/{artifact}-{version}-installer.jar"
        ),
        save_path: PathBuf::from(format!("temp-neoforge-{version}"))
            .join(format!("{artifact}-{version}-installer.jar")),
        size: None,
        sha1: None,
    };
    Ok((id, task))
}

/// 安装器写出的版本目录是否含可启动的 profile：存在 `<id>.json` 且继承指定原版
pub fn installed_profile(game_path: &Path, candidates: &[String], mc: &str) -> Option<String> {
    for id in candidates {
        let path = game_path
            .join("versions")
            .join(id)
            .join(format!("{id}.json"));
        let Ok(file) = File::open(&path) else {
            continue;
        };
        let Ok(meta) = serde_json::from_reader::<_, InstalledProfileMeta>(BufReader::new(file))
        else {
            continue;
        };
        if meta.inherits_from.as_deref() == Some(mc)
            && meta.main_class.as_deref().is_some_and(|s| !s.is_empty())
        {
            return Some(id.clone());
        }
    }
    None
}

/// 获取Fabric列表
pub async fn list_fabric(mcversion: &str) -> Result<Vec<Fabric>, DownloadError> {
    list_fabric_with_mirrors(mcversion, &super::MirrorConfig::default()).await
}

/// 按镜像配置获取 Fabric 列表，镜像失败时自动回退官方源
pub async fn list_fabric_with_mirrors(
    mcversion: &str,
    mirrors: &super::MirrorConfig,
) -> Result<Vec<Fabric>, DownloadError> {
    let official_url = format!("https://meta.fabricmc.net/v2/versions/loader/{mcversion}");
    let mirror_url = mirrors.rewrite_fabric_meta(&official_url);
    let bytes = get_bytes_with_fallback(mirror_url, &official_url).await?;
    let items: Vec<FabricApiItem> = serde_json::from_slice(&bytes)?;

    Ok(items
        .into_iter()
        .map(|item| Fabric {
            loader_version: item.loader.version,
            intermediary_version: item.intermediary.version,
        })
        .collect())
}

/// 获取Forge列表 官方没有json，使用BMCLAPI2
pub async fn list_forge(mcversion: &String) -> Result<Vec<Forge>, DownloadError> {
    let url = format!("https://bmclapi2.bangbang93.com/forge/minecraft/{mcversion}");
    let items: Vec<ForgeApiItem> = http_client()
        .get(url)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let mut forge_list: Vec<Forge> = items
        .into_iter()
        .map(|item| Forge {
            version: item.version,
            branch: item.branch.unwrap_or_default(),
            modified: item.modified,
        })
        .collect();

    forge_list.sort_by(|a, b| b.modified.cmp(&a.modified));

    Ok(forge_list)
}

/// 获取下载列表
pub async fn list_game(path: &Path) -> Result<Vec<MCDL>, DownloadError> {
    list_game_with_mirrors(path, &super::MirrorConfig::default()).await
}

/// 按镜像配置获取原版版本清单，镜像失败时自动回退官方源
pub async fn list_game_with_mirrors(
    path: &Path,
    mirrors: &super::MirrorConfig,
) -> Result<Vec<MCDL>, DownloadError> {
    let official_url = "https://launchermeta.mojang.com/mc/game/version_manifest_v2.json";
    let mirror_url = mirrors.rewrite_game_url(official_url);
    // 先检查状态码，避免把错误页写成 version_manifest_v2.json
    let text = get_text_with_fallback(mirror_url, official_url).await?;

    // 储存json，与官启一致
    let versions_dir = path.join("versions");
    create_dir_all(&versions_dir)?;
    write(versions_dir.join("version_manifest_v2.json"), &text)?;

    // 开始解析（只提取所需字段，跳过无用字段）
    let manifest: VersionManifestResponse = serde_json::from_str(&text)?;
    let mut game_list = Vec::with_capacity(manifest.versions.len());
    for version in manifest.versions {
        let game = MCDL {
            game_type: mc_type(&version.game_type).ok_or(DownloadError::DataInvalid)?,
            url: version.url,
            version: version.id,
            sha1: version.sha1,
        };
        game_list.push(game);
    }

    Ok(game_list)
}

pub async fn download_fabric(
    mc_path: &Path,
    mc_version: &str,
    fabric: Fabric,
) -> Result<(), DownloadError> {
    download_fabric_with_mirrors(mc_path, mc_version, fabric, &super::MirrorConfig::default()).await
}

pub async fn download_fabric_with_mirrors(
    mc_path: &Path,
    mc_version: &str,
    fabric: Fabric,
    mirrors: &super::MirrorConfig,
) -> Result<(), DownloadError> {
    let name = format!(
        "fabric-loader-{fabric_version}-{mc_version}",
        fabric_version = fabric.loader_version,
    );

    if !version_token(mc_version) || !version_token(&fabric.loader_version) {
        return Err(DownloadError::DataInvalid);
    }

    let official_url = format!(
        "https://meta.fabricmc.net/v2/versions/loader/{mc_version}/{fabric_version}/profile/json",
        fabric_version = fabric.loader_version,
    );
    let mirror_url = mirrors.rewrite_fabric_meta(&official_url);
    i_download_profile(mc_path, mc_version, &name, mirror_url, &official_url).await
}

pub fn download_forge(mcversion: &str, forge: Forge, mirror: &str) -> TaskInfo {
    let forge_url = format!(
        "{mirror}/maven/net/minecraftforge/forge/{mcversion}-{version}/forge-{mcversion}-{version}-installer.jar",
        version = forge.version
    );

    let forge_path = PathBuf::from(format!(
        "temp-forge-{mcversion}-{version}",
        version = forge.version
    ))
    .join(format!(
        "forge-{mcversion}-{version}-installer.jar",
        version = forge.version
    ));

    TaskInfo {
        url: forge_url,
        save_path: forge_path,
        size: None,
        sha1: None,
    }
}

pub async fn download_mc(mc_path: &Path, mcdl: MCDL) -> Result<(), DownloadError> {
    download_mc_with_mirrors(mc_path, mcdl, &super::MirrorConfig::default()).await
}

pub async fn download_mc_with_mirrors(
    mc_path: &Path,
    mcdl: MCDL,
    mirrors: &super::MirrorConfig,
) -> Result<(), DownloadError> {
    let dir = mc_path.join("versions").join(&mcdl.version);
    let path = dir.join(format!("{}.json", mcdl.version));
    if !needs_redownload(&path, mcdl.sha1.as_deref()).await? {
        return Ok(());
    }
    remove_file_if_exists(&path)?;
    create_dir_all(&dir)?;

    if let Some(mirror_url) = mirrors.rewrite_game_url(&mcdl.url) {
        match download(mirror_url, &path, 2, mcdl.sha1.as_deref()).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                log::warn!(
                    "Mirrored version JSON download failed ({e}), falling back to official source"
                );
                let _ = remove_file_if_exists(&path);
            }
        }
    }

    download(mcdl.url, &path, 3, mcdl.sha1.as_deref()).await?;

    Ok(())
}
