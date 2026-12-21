//! LauncherError：错误类型转换

use app::LauncherError;

#[test]
fn boxed_error_conversion_does_not_recurse() {
    let boxed: Box<dyn std::error::Error> = Box::new(std::io::Error::other("clipboard failed"));
    let err: LauncherError = boxed.into();
    match err {
        LauncherError::ClientError(msg) => assert!(msg.contains("clipboard failed")),
        other => panic!("expected ClientError, got {other:?}"),
    }
}
