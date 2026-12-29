//! utils

use log::{info, warn};
use sha1::{Digest, Sha1};
use std::env::consts as env;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// 检查参数是否可以添加
pub fn check_rules(n: &serde_json::Value) -> bool {
    // 获取操作系统名称
    let os = if env::OS == "macOS" { "osx" } else { env::OS };

    if let Some(array) = n.as_array() {
        for r in array {
            if !r["features"].is_null() {
                // 暂时不支持
                return false;
            }
            if r["os"].is_null() {
                continue;
            } // 无意义rule
            if r["action"] == "allow" {
                if r["os"]["arch"].is_string() && r["os"]["arch"] != env::ARCH {
                    // debug!("ALLOW: {} not match {}", r["os"]["arch"], env::ARCH);
                    return false;
                }
                if r["os"]["name"].is_string() && r["os"]["name"] != os {
                    // debug!("ALLOW: {} not match {}", r["os"]["name"], os);
                    return false;
                }
            } else if r["action"] == "disallow" {
                if r["os"]["arch"].is_string() && r["os"]["arch"] == env::ARCH {
                    // debug!("DISALLOW: {} match {}", r["os"]["arch"], env::ARCH);
                    return false;
                }
                if r["os"]["name"].is_string() && r["os"]["name"] == os {
                    // debug!("DISALLOW: {} match {}", r["os"]["name"], os);
                    return false;
                }
            }
        }
    } else {
        warn!("Failed to get rules");
    }
    true
}

/// 单文件下载失败。错误来源保留原始类型，供上层日志与诊断使用。
#[derive(Debug, thiserror::Error)]
pub enum DLError {
    #[error("I/O error: {0}")]
    IOError(#[from] std::io::Error),
    #[error("HTTP request failed: {0}")]
    ReqwestError(#[from] reqwest::Error),
}

/// 代理配置错误；诊断文本不包含原始代理地址或凭据
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("Invalid proxy URL format")]
    InvalidFormat,
    #[error("Failed to build HTTP client")]
    BuildFailed(#[source] reqwest::Error),
}

static PROXY_URL: std::sync::LazyLock<std::sync::RwLock<Option<String>>> =
    std::sync::LazyLock::new(|| std::sync::RwLock::new(None));

/// 全局共享的 HTTP 客户端：复用同一套 TLS 根证书库与连接池，避免多处重复初始化。
/// 整体超时按请求单独设置，以免影响大文件下载。
static CLIENT: std::sync::LazyLock<std::sync::RwLock<reqwest::Client>> =
    std::sync::LazyLock::new(|| {
        std::sync::RwLock::new(build_http_client(None).unwrap_or_default())
    });

/// 校验代理地址；空串表示禁用代理。仅允许 http/https/socks5/socks5h 且必须含主机名。
pub fn validate_proxy_url(raw: &str) -> Result<Option<String>, ProxyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let url = reqwest::Url::parse(trimmed).map_err(|_| ProxyError::InvalidFormat)?;
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
        || url.host_str().is_none_or(str::is_empty)
    {
        return Err(ProxyError::InvalidFormat);
    }
    Ok(Some(trimmed.to_owned()))
}

/// 构造带默认超时的 HTTP 客户端，可选应用全局代理
pub fn build_http_client(proxy: Option<&str>) -> Result<reqwest::Client, ProxyError> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .read_timeout(std::time::Duration::from_secs(30));
    if let Some(url) = proxy {
        let proxy = reqwest::Proxy::all(url).map_err(|_| ProxyError::InvalidFormat)?;
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|err| ProxyError::BuildFailed(err.without_url()))
}

/// 更新全局共享 HTTP 客户端的代理配置并返回新客户端
pub fn set_http_proxy(proxy: Option<&str>) -> Result<reqwest::Client, ProxyError> {
    let normalized = match proxy {
        Some(raw) => validate_proxy_url(raw)?,
        None => None,
    };
    let client = build_http_client(normalized.as_deref())?;
    *PROXY_URL.write().unwrap_or_else(|e| e.into_inner()) = normalized;
    *CLIENT.write().unwrap_or_else(|e| e.into_inner()) = client.clone();
    Ok(client)
}

/// 将当前全局代理配置应用到自定义 ClientBuilder
pub fn apply_http_proxy(
    builder: reqwest::ClientBuilder,
) -> Result<reqwest::ClientBuilder, ProxyError> {
    let proxy = PROXY_URL.read().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(url) = proxy {
        let proxy = reqwest::Proxy::all(url).map_err(|_| ProxyError::InvalidFormat)?;
        Ok(builder.proxy(proxy))
    } else {
        Ok(builder)
    }
}

/// 获取全局共享的 HTTP 客户端
pub fn http_client() -> reqwest::Client {
    CLIENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 同步计算文件的sha1（小写十六进制）
pub fn sha1_file_blocking(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// 计算文件的sha1（小写十六进制）
pub async fn sha1_file(path: &Path) -> std::io::Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || sha1_file_blocking(&path))
        .await
        .map_err(std::io::Error::other)?
}

/// 字节序列转小写十六进制
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// 下载单个文件，用于下载json
///
/// `sha1` 非空时校验下载内容，不一致则删除文件后重试
pub async fn download(
    url: String,
    path: &Path,
    max: usize,
    sha1: Option<&str>,
) -> Result<(), DLError> {
    info!("Start downloading {url}");
    let mut c = 0; // retry times
    loop {
        match download_once(&url, path, sha1).await {
            Ok(()) => {
                info!("Finish downloading {url}");
                return Ok(());
            }
            Err(e) => {
                if c >= max {
                    return Err(e);
                }
                warn!("Failed to download {url}. Reason: {e}. Retrying.");
                tokio::time::sleep(std::time::Duration::from_millis(500 * (c as u64 + 1))).await;
                c += 1;
            }
        }
    }
}

/// 下载并校验一次，校验失败时删除文件（不删除的话重试就会跳过写入）
async fn download_once(url: &str, path: &Path, sha1: Option<&str>) -> Result<(), DLError> {
    // 非 2xx 响应（如镜像返回的 404 错误页）按失败重试，不写入文件
    let bytes = http_client()
        .get(url)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    tokio::fs::write(path, &bytes).await?;
    let Some(sha1) = sha1 else {
        return Ok(());
    };

    let actual = to_hex(&Sha1::digest(&bytes));
    if actual.eq_ignore_ascii_case(sha1) {
        return Ok(());
    }
    remove_invalid(path).await;
    Err(DLError::IOError(std::io::Error::other(format!(
        "sha1 mismatch for {}: expected {sha1}, got {actual}",
        path.display()
    ))))
}

/// 删除校验失败的文件，删除失败只记录日志（重试时会覆盖写入）
async fn remove_invalid(path: &Path) {
    if let Err(e) = tokio::fs::remove_file(path).await {
        warn!(
            "Failed to remove the invalid file {}. Reason: {e}",
            path.display()
        );
    }
}

/// 获取文件所在文件夹；没有父目录时返回空路径
pub fn get_parent_dir(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new(""))
}

/// 在路径末尾追加后缀（不替换扩展名），用于 `<file>.sha1` 之类的同名缓存文件
pub fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut path = path.as_os_str().to_os_string();
    path.push(suffix);
    PathBuf::from(path)
}

/// 列出目录下所有文件夹
pub fn list_dir(path: &Path) -> std::io::Result<Vec<String>> {
    let mut result: Vec<String> = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        result.push(
            path.file_name()
                .ok_or(ErrorKind::InvalidData)?
                .to_str()
                .ok_or(ErrorKind::InvalidData)?
                .into(),
        );
    }
    Ok(result)
}
