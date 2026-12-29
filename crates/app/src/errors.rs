//! `app` 层统一错误：保留技术来源，并在边界映射为前端错误类别。

use std::io::ErrorKind;

use downloader::{DownloadManagerError, task::DownloadTaskError};
use frontend::MsgID;
use java::java::JavaInstallationError;
use mc::account::auth::AuthError;
use mc::{DownloadError, launch::LaunchError};

#[derive(Debug, thiserror::Error)]
pub enum LauncherError {
    #[error("Account config is invalid")]
    AccountConfigError,
    #[error("Invalid authentication username or password")]
    AuthInvalidCredentials,
    #[error("No Minecraft character profile found on this account")]
    AuthNoProfile,
    #[error("Authentication server rejected the request: {0}")]
    AuthServerRejected(String),
    #[error("Authentication session is not available")]
    AuthSessionNotFound,
    #[error("Invalid authentication server URL")]
    InvalidAuthServer,
    #[error("Runtime channel is closed")]
    ChannelClosed,
    #[error("Runtime channel receiver was already taken")]
    ChannelNotFound,
    #[error("Client operation failed: {0}")]
    ClientError(String),
    #[error("Connection failed")]
    ConnectionError,
    #[error("Directory is not empty")]
    DirNotEmpty,
    #[error("Download failed: {0}")]
    DownloadFailed(String),
    #[error("File already exists")]
    FileAlreadyExists,
    #[error("File is busy")]
    FileBusy,
    #[error("File not found")]
    FileNotFound,
    #[error("Game config is invalid")]
    GameConfigError,
    #[error("Operation interrupted")]
    Interrupted,
    #[error("Invalid proxy configuration")]
    InvalidProxy,
    #[error("Java config is invalid")]
    JavaConfigError,
    #[error("Java executable not found")]
    JavaExecutableNotFound,
    #[error("Java release file is invalid")]
    JavaReleaseFileInvalid,
    #[error("Launcher config is invalid")]
    LauncherConfigError,
    #[error("Login response is missing `{0}`")]
    LoginInvalid(&'static str),
    #[error("Instance or mod operation failed: {0}")]
    Mod(String),
    #[error("Network is unavailable")]
    NetworkError,
    #[error("Index out of range")]
    OutOfRange,
    #[error("Permission denied")]
    PermissionDenied,
    #[error("Failed to receive from a runtime channel")]
    RecvError,
    #[error("Failed to send to a runtime channel")]
    SendError,
    #[error("Download semaphore is closed: {0}")]
    SemaphoreError(#[from] tokio::sync::AcquireError),
    #[error("Task set not found")]
    TaskSetNotFound,
    #[error("I/O error: {0}")]
    Io(#[source] std::io::Error),
    #[error("Failed to parse launcher config: {0}")]
    Json(#[from] serde_json::Error),
    #[error("HTTP request failed: {0}")]
    Http(reqwest::Error),
    #[error("Internal runtime state is inconsistent")]
    Unknown,
}

impl From<utils::ProxyError> for LauncherError {
    fn from(_value: utils::ProxyError) -> Self {
        Self::InvalidProxy
    }
}

impl From<AuthError> for LauncherError {
    fn from(value: AuthError) -> Self {
        match value {
            AuthError::AuthorizationPending => Self::LoginInvalid("authorization_pending"),
            AuthError::DeserializationError(err) => Self::Json(err),
            AuthError::ExpiredToken => Self::LoginInvalid("expired_token"),
            AuthError::InvalidCredentials => Self::AuthInvalidCredentials,
            AuthError::InvalidServerUrl => Self::InvalidAuthServer,
            AuthError::MissingField(field) => Self::LoginInvalid(field),
            AuthError::NoProfile => Self::AuthNoProfile,
            AuthError::ReqwestError(err) => err.into(),
            AuthError::ServerRejected(msg) => Self::AuthServerRejected(msg),
            AuthError::SlowDown => Self::LoginInvalid("slow_down"),
        }
    }
}

impl From<DownloadManagerError> for LauncherError {
    fn from(value: DownloadManagerError) -> Self {
        match value {
            DownloadManagerError::TaskSetNotFound => Self::TaskSetNotFound,
            DownloadManagerError::Task(DownloadTaskError::Cancelled) => Self::Interrupted,
            DownloadManagerError::Task(DownloadTaskError::SemaphoreError(err)) => {
                Self::SemaphoreError(err)
            }
            DownloadManagerError::Task(DownloadTaskError::Request(err)) => err.into(),
            DownloadManagerError::Task(DownloadTaskError::Failed(reason)) => {
                Self::DownloadFailed(reason)
            }
            DownloadManagerError::Task(err) => Self::DownloadFailed(err.to_string()),
        }
    }
}

impl From<DownloadError> for LauncherError {
    fn from(value: DownloadError) -> Self {
        match value {
            DownloadError::DataInvalid => Self::GameConfigError,
            DownloadError::DeserializeError(err) => Self::Json(err),
            DownloadError::IOError(err) => err.into(),
            DownloadError::ReqwestError(err) => err.into(),
        }
    }
}

impl From<JavaInstallationError> for LauncherError {
    fn from(value: JavaInstallationError) -> Self {
        match value {
            JavaInstallationError::IOError(err) => err.into(),
            JavaInstallationError::JavaExecutableNotFound => Self::JavaExecutableNotFound,
            JavaInstallationError::PathIsEmpty => Self::JavaConfigError,
            JavaInstallationError::ReleaseFileInvalid
            | JavaInstallationError::InvalidVersionOutput(_) => Self::JavaReleaseFileInvalid,
        }
    }
}

impl From<LaunchError> for LauncherError {
    fn from(value: LaunchError) -> Self {
        match value {
            LaunchError::DataInvalid => Self::GameConfigError,
            LaunchError::DeserializeError(err) => Self::Json(err),
            LaunchError::IOError(err) => err.into(),
            LaunchError::NotFound => Self::FileNotFound,
            LaunchError::ReqwestError(err) => err.into(),
        }
    }
}

impl From<reqwest::Error> for LauncherError {
    fn from(value: reqwest::Error) -> Self {
        // 请求 URL 可能包含签名或令牌；展示和日志只使用移除 URL 后的错误。
        Self::Http(value.without_url())
    }
}

impl From<std::io::Error> for LauncherError {
    fn from(value: std::io::Error) -> Self {
        match value.kind() {
            ErrorKind::AlreadyExists => Self::FileAlreadyExists,
            ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::NotConnected => Self::ConnectionError,
            ErrorKind::DirectoryNotEmpty => Self::DirNotEmpty,
            ErrorKind::ExecutableFileBusy => Self::FileBusy,
            ErrorKind::NotFound => Self::FileNotFound,
            ErrorKind::Interrupted => Self::Interrupted,
            ErrorKind::NetworkDown | ErrorKind::NetworkUnreachable => Self::NetworkError,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::PermissionDenied,
            _ => Self::Io(value),
        }
    }
}

impl From<Box<dyn std::error::Error>> for LauncherError {
    fn from(value: Box<dyn std::error::Error>) -> Self {
        Self::ClientError(value.to_string())
    }
}

impl<T> From<tokio::sync::mpsc::error::SendError<T>> for LauncherError {
    fn from(_value: tokio::sync::mpsc::error::SendError<T>) -> Self {
        Self::ChannelClosed
    }
}

impl LauncherError {
    /// 前端展示用的本地化错误类别与明细文本（与日志的 `Display` 相互独立）。
    ///
    /// 返回的明细只含技术诊断，不含账号令牌或请求 URL。
    pub fn ui_msg(&self) -> (MsgID, String) {
        match self {
            Self::AccountConfigError => (MsgID::AccountConfig, String::new()),
            Self::AuthInvalidCredentials => (MsgID::AuthInvalidCredentials, String::new()),
            Self::AuthNoProfile => (MsgID::AuthNoProfile, String::new()),
            Self::AuthServerRejected(detail) => (MsgID::AuthServerRejected, detail.clone()),
            Self::AuthSessionNotFound => (MsgID::AuthSession, String::new()),
            Self::InvalidAuthServer => (MsgID::InvalidAuthServer, String::new()),
            Self::ChannelClosed | Self::ChannelNotFound | Self::SendError | Self::RecvError => {
                (MsgID::InternalChannel, String::new())
            }
            Self::ClientError(detail) => (MsgID::Client, detail.clone()),
            Self::ConnectionError => (MsgID::Connection, String::new()),
            Self::DirNotEmpty => (MsgID::DirectoryNotEmpty, String::new()),
            Self::DownloadFailed(detail) => (MsgID::Download, detail.clone()),
            Self::FileAlreadyExists => (MsgID::FileAlreadyExists, String::new()),
            Self::FileBusy => (MsgID::FileBusy, String::new()),
            Self::FileNotFound => (MsgID::FileNotFound, String::new()),
            Self::GameConfigError => (MsgID::GameConfig, String::new()),
            Self::Mod(detail) => (MsgID::InstanceError, detail.clone()),
            Self::Interrupted => (MsgID::Interrupted, String::new()),
            Self::InvalidProxy => (MsgID::InvalidProxy, String::new()),
            Self::JavaConfigError => (MsgID::JavaConfig, String::new()),
            Self::JavaExecutableNotFound => (MsgID::JavaNotFound, String::new()),
            Self::JavaReleaseFileInvalid => (MsgID::JavaReleaseInvalid, String::new()),
            Self::LauncherConfigError | Self::Json(_) => {
                (MsgID::LauncherConfig, self.i_json_detail())
            }
            Self::LoginInvalid(field) => (MsgID::LoginInvalid, (*field).to_string()),
            Self::SemaphoreError(err) => (MsgID::InternalSync, err.to_string()),
            Self::NetworkError => (MsgID::Network, String::new()),
            Self::OutOfRange => (MsgID::OutOfRange, String::new()),
            Self::PermissionDenied => (MsgID::PermissionDenied, String::new()),
            Self::Http(err) => (MsgID::Request, err.to_string()),
            Self::Io(err) => (MsgID::Unknown, err.to_string()),
            Self::TaskSetNotFound => (MsgID::TaskSetNotFound, String::new()),
            Self::Unknown => (MsgID::Unknown, String::new()),
        }
    }

    fn i_json_detail(&self) -> String {
        match self {
            Self::Json(err) => err.to_string(),
            _ => String::new(),
        }
    }
}
