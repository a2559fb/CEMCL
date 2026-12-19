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

#[derive(Debug)]
pub enum DLError {
    IOError(tokio::io::Error),
    ReqwestError(reqwest::Error),
}

impl std::fmt::Display for DLError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DLError::IOError(e) => write!(f, "{e}"),
            DLError::ReqwestError(e) => write!(f, "{e}"),
        }
    }
}

impl From<reqwest::Error> for DLError {
    fn from(value: reqwest::Error) -> Self {
        DLError::ReqwestError(value)
    }
}

impl From<tokio::io::Error> for DLError {
    fn from(value: tokio::io::Error) -> Self {
        DLError::IOError(value)
    }
}

/// 全局共享的 HTTP 客户端：复用同一套 TLS 根证书库与连接池，避免多处重复初始化。
/// 整体超时按请求单独设置，以免影响大文件下载。
static CLIENT: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .read_timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap_or_default()
});

/// 获取全局共享的 HTTP 客户端
pub fn http_client() -> &'static reqwest::Client {
    &CLIENT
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
    let bytes = CLIENT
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
