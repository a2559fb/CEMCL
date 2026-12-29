//! 更新检查器：语义化版本比较与本地回环模拟 GitHub Releases API 测试

use app::updater::{check_for_updates, is_newer_version, parse_semver};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn serve_once(status: &str, body: &str) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        let _ = socket.read(&mut buf).await;
        let _ = socket.write_all(response.as_bytes()).await;
    });
    (format!("http://{addr}/releases/latest"), task)
}

#[test]
fn semver_parsing_and_comparison() {
    assert_eq!(parse_semver("0.4.0"), Some((0, 4, 0, false)));
    assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3, false)));
    assert_eq!(parse_semver("V1.2.3-rc.1"), Some((1, 2, 3, true)));
    assert_eq!(parse_semver("1.2.3+build.4"), Some((1, 2, 3, false)));
    assert_eq!(parse_semver("1.2"), None);
    assert_eq!(parse_semver("1.2.3.4"), None);
    assert_eq!(parse_semver("invalid"), None);

    assert!(is_newer_version("0.4.0", "v0.5.0"));
    assert!(is_newer_version("0.4.0", "0.4.1"));
    assert!(is_newer_version("0.4.0", "1.0.0"));
    assert!(is_newer_version("0.4.0-rc.1", "0.4.0"));
    assert!(!is_newer_version("0.4.0", "0.4.0"));
    assert!(!is_newer_version("0.4.0", "v0.3.9"));
    assert!(!is_newer_version("0.4.0", "0.4.0-rc.1"));
    assert!(!is_newer_version("0.4.0", "not-a-version"));
}

#[tokio::test]
async fn check_for_updates_handles_newer_same_draft_and_error() {
    let (url, task) = serve_once(
        "200 OK",
        r#"{"tag_name":"v0.5.0","html_url":"https://example.invalid/release/0.5.0","draft":false}"#,
    )
    .await;
    let info = check_for_updates("0.4.0", &url).await.unwrap().unwrap();
    assert_eq!(info.latest_version, "0.5.0");
    assert_eq!(info.release_url, "https://example.invalid/release/0.5.0");
    task.await.unwrap();

    let (url, task) = serve_once(
        "200 OK",
        r#"{"tag_name":"v0.4.0","html_url":"https://example.invalid/release/0.4.0","draft":false}"#,
    )
    .await;
    assert_eq!(check_for_updates("0.4.0", &url).await.unwrap(), None);
    task.await.unwrap();

    let (url, task) = serve_once(
        "200 OK",
        r#"{"tag_name":"v0.6.0","html_url":"https://example.invalid/release/0.6.0","draft":true}"#,
    )
    .await;
    assert_eq!(check_for_updates("0.4.0", &url).await.unwrap(), None);
    task.await.unwrap();

    let (url, task) = serve_once("500 Internal Server Error", r#"{"message":"boom"}"#).await;
    assert!(check_for_updates("0.4.0", &url).await.is_err());
    task.await.unwrap();
}
