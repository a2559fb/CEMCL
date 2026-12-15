//! Get Manifests

use serde_json::Value;
use std::fs::{create_dir_all, write};
use std::path::{Path, PathBuf};
use utils::download;

use crate::{
    MCType,
    download::{DownloadError, TaskInfo, needs_redownload, remove_file_if_exists},
};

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
    if !version_token(mc) {
        return Err(DownloadError::DataInvalid);
    }
    let response = reqwest::get(format!("{QUILT_META}/{mc}")).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        // 该原版版本没有 Quilt 支持
        return Ok(Vec::new());
    }
    let data: Value = response.error_for_status()?.json().await?;
    quilt_versions(&data)
}

pub fn validate_profile(data: &[u8], id: &str, mc: &str) -> Result<(), DownloadError> {
    let profile: Value = serde_json::from_slice(data)?;
    if profile["id"] != id
        || profile["inheritsFrom"] != mc
        || profile["mainClass"].as_str().is_none_or(str::is_empty)
        || !profile["libraries"].is_array()
    {
        return Err(DownloadError::DataInvalid);
    }
    Ok(())
}

pub async fn download_quilt(root: &Path, mc: &str, loader: &str) -> Result<String, DownloadError> {
    if !version_token(loader) || !version_token(mc) {
        return Err(DownloadError::DataInvalid);
    }
    let id = format!("quilt-loader-{loader}-{mc}");
    let dir = root.join("versions").join(&id);
    let path = dir.join(format!("{id}.json"));
    if path.try_exists()? {
        validate_profile(&std::fs::read(path)?, &id, mc)?;
    } else {
        let data = reqwest::get(format!("{QUILT_META}/{mc}/{loader}/profile/json"))
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        validate_profile(&data, &id, mc)?;
        create_dir_all(&dir)?;
        write(path, data)?;
    }
    Ok(id)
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
    let Some(prefix) = neoforge_prefix(mc) else {
        return Ok(Vec::new());
    };
    let _ = prefix;
    let artifact = neo_artifact(mc);
    let data: Value = reqwest::get(format!("{NEOFORGE_VERSIONS}/{artifact}"))
        .await?
        .error_for_status()?
        .json()
        .await?;
    neoforge_versions(mc, &data)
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
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if json["inheritsFrom"] == mc && json["mainClass"].as_str().is_some_and(|s| !s.is_empty()) {
            return Some(id.clone());
        }
    }
    None
}

/// 获取Fabric列表
pub async fn list_fabric(mcversion: &str) -> Result<Vec<Fabric>, DownloadError> {
    let mut fabric_list = Vec::new();

    let url = String::from("https://meta.fabricmc.net/v2/versions/loader/") + mcversion;
    let text = reqwest::get(url).await?.error_for_status()?.text().await?;
    let json = serde_json::from_str::<Value>(&text)?;

    for version in json.as_array().ok_or(DownloadError::DataInvalid)? {
        let loader_version = version["loader"]["version"]
            .as_str()
            .ok_or(DownloadError::DataInvalid)?
            .to_string();
        let intermediary_version = version["intermediary"]["version"]
            .as_str()
            .ok_or(DownloadError::DataInvalid)?
            .to_string();

        let fabric = Fabric {
            loader_version: loader_version,
            intermediary_version: intermediary_version,
        };

        fabric_list.push(fabric);
    }

    Ok(fabric_list)
}

/// 获取Forge列表 官方没有json，使用BMCLAPI2
pub async fn list_forge(mcversion: &String) -> Result<Vec<Forge>, DownloadError> {
    let mut forge_list = Vec::new();

    let url = String::from("https://bmclapi2.bangbang93.com/forge/minecraft/") + mcversion;
    let text = reqwest::get(url).await?.error_for_status()?.text().await?;
    let json = serde_json::from_str::<Value>(&text)?;

    for version in json.as_array().ok_or(DownloadError::DataInvalid)? {
        let branch = if let Some(branch) = version["branch"].as_str() {
            branch.to_string()
        } else {
            String::new()
        };

        let modified = version["modified"]
            .as_str()
            .ok_or(DownloadError::DataInvalid)?
            .to_string();

        let forge = Forge {
            version: version["version"]
                .as_str()
                .ok_or(DownloadError::DataInvalid)?
                .to_string(),
            branch: branch,
            modified: modified,
        };

        forge_list.push(forge);
    }

    forge_list.sort_by(|a, b| b.modified.cmp(&a.modified));

    Ok(forge_list)
}

/// 获取下载列表
pub async fn list_game(path: &Path) -> Result<Vec<MCDL>, DownloadError> {
    let mut game_list = Vec::new();

    // 下载列表
    // 先检查状态码，避免把错误页写成 version_manifest_v2.json
    let text = reqwest::get("https://launchermeta.mojang.com/mc/game/version_manifest_v2.json")
        .await?
        .error_for_status()?
        .text()
        .await?;

    // 储存json，与官启一致
    let versions_dir = path.join("versions");
    create_dir_all(&versions_dir)?;
    write(versions_dir.join("version_manifest_v2.json"), &text)?;

    // 开始解析
    let json = serde_json::from_str::<Value>(&text)?;

    for version in json["versions"]
        .as_array()
        .ok_or(DownloadError::DataInvalid)?
    {
        let game = MCDL {
            game_type: mc_type(version["type"].as_str().ok_or(DownloadError::DataInvalid)?)
                .ok_or(DownloadError::DataInvalid)?,
            url: version["url"]
                .as_str()
                .ok_or(DownloadError::DataInvalid)?
                .to_string(),
            version: version["id"]
                .as_str()
                .ok_or(DownloadError::DataInvalid)?
                .to_string(),
            sha1: version["sha1"].as_str().map(str::to_string),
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
    let name = format!(
        "fabric-loader-{fabric_version}-{mc_version}",
        fabric_version = fabric.loader_version,
    );

    let dir = mc_path.join("versions").join(&name);
    create_dir_all(&dir)?;

    let url = format!(
        "https://meta.fabricmc.net/v2/versions/loader/{mc_version}/{fabric_version}/profile/json",
        fabric_version = fabric.loader_version,
    );
    let save_path = dir.join(format!("{name}.json"));

    download(url, &save_path, 3, None).await?;
    Ok(())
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
    let dir = mc_path.join("versions").join(&mcdl.version);
    let path = dir.join(format!("{}.json", mcdl.version));
    if !needs_redownload(&path, mcdl.sha1.as_deref()).await? {
        return Ok(());
    }
    remove_file_if_exists(&path)?;
    create_dir_all(&dir)?;

    download(mcdl.url, &path, 3, mcdl.sha1.as_deref()).await?;

    Ok(())
}
