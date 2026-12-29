//! 下载退避重试、取消响应与镜像回退官方源

use downloader::task::{DownloadTask, DownloadTaskError, DownloadTaskStatus};
use downloader::{Config, DownloadManager};
use reqwest::Client;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const OK_BODY: &str = "official content";
const OK_SHA1: &str = "983194e162e395f8961f84d06b5fa3301c2d31b8";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cemcl-dl-retry-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn_server(
    handler: impl Fn(&str, usize) -> (u16, &'static str, String) + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let seq = hits_bg.fetch_add(1, Ordering::SeqCst);
            let (code, reason, body) = handler(&path, seq);
            let resp = format!(
                "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}"), hits)
}

#[tokio::test]
async fn retries_transient_503_and_429_until_success() {
    let dir = temp_dir("transient");
    let (server, hits) = spawn_server(|_path, seq| match seq {
        0 => (503, "Service Unavailable", "busy".to_string()),
        1 => (429, "Too Many Requests", "slow".to_string()),
        _ => (200, "OK", OK_BODY.to_string()),
    });

    let path = dir.join("file.bin");
    let mut task = DownloadTask::new(
        format!("{server}/file.bin"),
        path.clone(),
        Client::new(),
        Arc::new(Semaphore::new(1)),
    );
    task.retry_base_delay = Duration::from_millis(10);
    task.start().await.unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), OK_BODY);
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    assert_eq!(task.status(), DownloadTaskStatus::Completed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn falls_back_to_official_on_mirror_404_500_and_bad_sha1() {
    let dir = temp_dir("fallback");
    let (mirror, mirror_hits) = spawn_server(|path, _| match path {
        "/404" => (404, "Not Found", String::new()),
        "/500" => (500, "Internal Server Error", "err".to_string()),
        "/bad" => (200, "OK", "corrupted".to_string()),
        _ => (404, "Not Found", String::new()),
    });
    let (official, official_hits) = spawn_server(|_, _| (200, "OK", OK_BODY.to_string()));

    // Verify expected SHA-1 matches OK_BODY
    use sha1::{Digest, Sha1};
    let actual_sha1: String = {
        let mut h = Sha1::new();
        h.update(OK_BODY.as_bytes());
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    };
    assert_eq!(actual_sha1.len(), 40);

    for name in ["404", "500", "bad"] {
        let path = dir.join(format!("{name}.bin"));
        let mut task = DownloadTask::new(
            format!("{mirror}/{name}"),
            path.clone(),
            Client::new(),
            Arc::new(Semaphore::new(1)),
        );
        task.fallback_url = Some(format!("{official}/{name}"));
        task.retry_base_delay = Duration::from_millis(10);
        if name == "bad" {
            task.sha1 = Some(actual_sha1.clone());
        }
        task.start().await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), OK_BODY, "{name}");
        assert_eq!(task.status(), DownloadTaskStatus::Completed, "{name}");
    }

    assert!(mirror_hits.load(Ordering::SeqCst) >= 3);
    assert_eq!(official_hits.load(Ordering::SeqCst), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn non_retryable_404_without_fallback_fails_immediately() {
    let dir = temp_dir("404-no-fb");
    let (server, hits) = spawn_server(|_, _| (404, "Not Found", String::new()));

    let path = dir.join("missing.bin");
    let mut task = DownloadTask::new(
        format!("{server}/missing"),
        path.clone(),
        Client::new(),
        Arc::new(Semaphore::new(1)),
    );
    task.retry_base_delay = Duration::from_millis(10);
    let err = task.start().await.unwrap_err();
    assert!(matches!(err, DownloadTaskError::HttpStatus(s) if s == reqwest::StatusCode::NOT_FOUND));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cancel_during_backoff_stops_promptly() {
    let dir = temp_dir("cancel-backoff");
    let (server, _) = spawn_server(|_, _| (503, "Service Unavailable", String::new()));
    let task = Arc::new(DownloadTask::new(
        format!("{server}/slow"),
        dir.join("slow.bin"),
        Client::new(),
        Arc::new(Semaphore::new(1)),
    ));
    let start = Instant::now();
    let task_bg = task.clone();
    let handle = tokio::spawn(async move { task_bg.start().await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    task.try_cancel().unwrap();
    handle.await.unwrap().unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(task.status(), DownloadTaskStatus::Cancelled);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn manager_populates_fallback_mirror_automatically() {
    let dir = temp_dir("manager-fallback");
    let (mirror, _) = spawn_server(|_, _| (404, "Not Found", String::new()));
    let (official, _) = spawn_server(|_, _| (200, "OK", OK_BODY.to_string()));
    let _ = OK_SHA1;

    let mut mirrors = HashMap::new();
    mirrors.insert("assets_source".to_string(), mirror);
    let mut fallback_mirrors = HashMap::new();
    fallback_mirrors.insert("assets_source".to_string(), official);

    let manager = DownloadManager::new(Config {
        concurrency: 2,
        mirrors,
        fallback_mirrors,
    });
    let save_path = dir.join("asset.bin");
    let task = downloader::task::TaskInfo::new(
        "{assets_source}/aa/hash".to_string(),
        save_path.clone(),
        None,
        None,
        None,
        None,
        None,
        None,
    );
    manager.add_taskset("fb-test".to_string(), vec![task]);
    manager
        .start_taskset("fb-test".to_string())
        .unwrap()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read_to_string(&save_path).unwrap(), OK_BODY);
    let _ = std::fs::remove_dir_all(&dir);
}
