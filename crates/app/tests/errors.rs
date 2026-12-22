//! LauncherError：错误来源、边界映射与敏感信息清理

use std::error::Error as _;

use app::LauncherError;
use frontend::MsgID;
use mc::{DownloadError, account::auth::AuthError};

#[test]
fn boxed_error_conversion_does_not_recurse() {
    let boxed: Box<dyn std::error::Error> = Box::new(std::io::Error::other("clipboard failed"));
    let err: LauncherError = boxed.into();
    match err {
        LauncherError::ClientError(msg) => assert!(msg.contains("clipboard failed")),
        other => panic!("expected ClientError, got {other:?}"),
    }
}

#[test]
fn json_errors_are_config_errors_with_details() {
    let source = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    let expected = source.to_string();
    let err = LauncherError::from(source);

    assert!(matches!(err, LauncherError::Json(_)));
    assert!(err.source().is_some());
    let (id, detail) = err.ui_msg();
    assert!(matches!(id, MsgID::LauncherConfig));
    assert_eq!(detail, expected);
}

#[test]
fn io_classification_preserves_unclassified_source() {
    let not_found = LauncherError::from(std::io::Error::from(std::io::ErrorKind::NotFound));
    assert!(matches!(not_found, LauncherError::FileNotFound));

    let other = LauncherError::from(std::io::Error::other("disk failure"));
    assert!(matches!(other, LauncherError::Io(_)));
    assert_eq!(other.source().unwrap().to_string(), "disk failure");
    let (id, detail) = other.ui_msg();
    assert!(matches!(id, MsgID::Unknown));
    assert_eq!(detail, "disk failure");
}

#[test]
fn missing_auth_field_keeps_stable_field_name() {
    let err = LauncherError::from(AuthError::MissingField("refresh_token"));
    assert!(matches!(err, LauncherError::LoginInvalid("refresh_token")));
    let (id, detail) = err.ui_msg();
    assert!(matches!(id, MsgID::LoginInvalid));
    assert_eq!(detail, "refresh_token");
}

#[test]
fn download_source_is_preserved_until_the_app_boundary() {
    let source = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    let err = DownloadError::from(source);
    assert!(matches!(err, DownloadError::DeserializeError(_)));
    assert!(err.source().is_some());
    assert!(matches!(LauncherError::from(err), LauncherError::Json(_)));
}

#[tokio::test]
async fn request_errors_drop_sensitive_urls() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        // 丢弃连接，让 reqwest 生成一个本地、确定性的请求错误。
        drop(listener.accept());
    });

    let source = reqwest::Client::new()
        .get(format!("http://{addr}/download?access_token=secret"))
        .send()
        .await
        .unwrap_err();
    assert!(source.url().is_some());
    server.join().unwrap();

    let err = LauncherError::from(source);
    let (id, detail) = err.ui_msg();
    assert!(matches!(id, MsgID::Request));
    assert!(!detail.contains("access_token"));
    assert!(!detail.contains("secret"));
    assert!(!detail.contains(&addr.to_string()));
}
