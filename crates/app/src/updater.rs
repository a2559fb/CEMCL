//! 启动器新版本检查（GitHub Releases API）

use serde::Deserialize;
use std::time::Duration;
use utils::http_client;

use crate::LauncherError;

pub const DEFAULT_RELEASE_API: &str = "https://api.github.com/repos/a2559fb/CEMCL/releases/latest";
const UPDATE_TIMEOUT: Duration = Duration::from_secs(15);
const USER_AGENT: &str = concat!(
    "CEMCL/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/a2559fb/CEMCL)"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub release_url: String,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
}

/// 解析 `major.minor.patch[-prerelease]`，返回 `(major, minor, patch, is_prerelease)`
pub fn parse_semver(s: &str) -> Option<(u64, u64, u64, bool)> {
    let stripped = s
        .trim()
        .strip_prefix('v')
        .or_else(|| s.trim().strip_prefix('V'))
        .unwrap_or_else(|| s.trim());
    let (core, is_pre) = match stripped.split_once('-') {
        Some((core, _)) => (core, true),
        None => (stripped, false),
    };
    let core = core.split('+').next().unwrap_or(core);
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_pre))
}

/// 判断 `latest` 是否高于 `current`；同版本号时正式版高于预发布版
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(cur), Some(lat)) = (parse_semver(current), parse_semver(latest)) else {
        return false;
    };
    match (lat.0, lat.1, lat.2).cmp(&(cur.0, cur.1, cur.2)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => cur.3 && !lat.3,
    }
}

/// 请求 GitHub Releases API 检查是否存在新版本
pub async fn check_for_updates(
    current_version: &str,
    api_url: &str,
) -> Result<Option<UpdateInfo>, LauncherError> {
    let response = http_client()
        .get(api_url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(UPDATE_TIMEOUT)
        .send()
        .await?;
    let status = response.status();
    if !status.is_success() {
        return Err(LauncherError::ClientError(status.to_string()));
    }
    let release: GitHubRelease = response.json().await?;
    if release.draft {
        return Ok(None);
    }
    if is_newer_version(current_version, &release.tag_name) {
        let version = release
            .tag_name
            .trim()
            .strip_prefix('v')
            .or_else(|| release.tag_name.trim().strip_prefix('V'))
            .unwrap_or_else(|| release.tag_name.trim())
            .to_string();
        Ok(Some(UpdateInfo {
            latest_version: version,
            release_url: release.html_url,
        }))
    } else {
        Ok(None)
    }
}
