//! 下载错误：保留结构化原因，并正确传播到任务管理器

use std::error::Error as _;

use downloader::{DownloadManagerError, task::DownloadTaskError};

#[tokio::test]
async fn task_error_preserves_semaphore_source() {
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
    semaphore.close();
    let source = semaphore.acquire().await.unwrap_err();
    let expected = source.to_string();
    let err = DownloadTaskError::from(source);

    assert!(matches!(err, DownloadTaskError::SemaphoreError(_)));
    assert_eq!(err.source().unwrap().to_string(), expected);
}

#[tokio::test]
async fn manager_wraps_task_error_instead_of_flattening_it() {
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
    semaphore.close();
    let source = DownloadTaskError::from(semaphore.acquire().await.unwrap_err());
    let err = DownloadManagerError::from(source);

    assert!(matches!(
        &err,
        DownloadManagerError::Task(DownloadTaskError::SemaphoreError(_))
    ));
    assert!(err.source().is_some());
    assert!(err.to_string().contains("semaphore is closed"));
}

#[test]
fn manager_transparently_delegates_domain_errors() {
    let err = DownloadManagerError::from(DownloadTaskError::HttpStatus(
        reqwest::StatusCode::NOT_FOUND,
    ));
    assert!(err.source().is_none());
    assert_eq!(err.to_string(), "Download returned HTTP 404 Not Found");
}

#[test]
fn task_error_preserves_io_source() {
    let err = DownloadTaskError::from(std::io::Error::other("disk failure"));
    assert!(matches!(err, DownloadTaskError::Io(_)));
    assert_eq!(err.source().unwrap().to_string(), "disk failure");
}

#[test]
fn task_error_does_not_require_a_source_for_domain_failures() {
    let err = DownloadTaskError::RetriesExhausted("connection reset".into());
    assert!(err.source().is_none());
    assert_eq!(
        err.to_string(),
        "Download failed after retries: connection reset"
    );
}
