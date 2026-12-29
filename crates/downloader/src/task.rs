use futures::StreamExt;
use log::{error, info, warn};
use reqwest::Client;
use sha1::{Digest, Sha1};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
};
use tokio::{
    io::{AsyncWriteExt, BufWriter},
    sync::{Notify, Semaphore},
    time::Duration,
};

const MIN_WRITE_BUF: usize = 8 * 1024;
const MAX_WRITE_BUF: usize = 64 * 1024;
const SHA1_READ_BUF: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum DownloadTaskError {
    #[error("Download was cancelled")]
    Cancelled,
    #[error("Download failed: {0}")]
    Failed(String),
    #[error("Download returned HTTP {0}")]
    HttpStatus(reqwest::StatusCode),
    #[error("File I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP request failed: {0}")]
    Request(reqwest::Error),
    #[error("Download failed after retries: {0}")]
    RetriesExhausted(String),
    #[error("Download semaphore is closed: {0}")]
    SemaphoreError(#[from] tokio::sync::AcquireError),
    #[error("sha1 mismatch for {path}: expected {expected}, got {actual}")]
    Sha1Mismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
}

impl From<reqwest::Error> for DownloadTaskError {
    fn from(err: reqwest::Error) -> Self {
        // URL 可能带签名参数，只保留无 URL 的 reqwest 诊断信息。
        Self::Request(err.without_url())
    }
}

/// 下载状态
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadTaskStatus {
    Pending = 0,
    Downloading = 1,
    Paused = 2,
    Completed = 3,
    Failed = 4,
    Cancelled = 5,
}

impl DownloadTaskStatus {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Pending,
            1 => Self::Downloading,
            2 => Self::Paused,
            3 => Self::Completed,
            4 => Self::Failed,
            5 => Self::Cancelled,
            _ => Self::Failed,
        }
    }
}

#[derive(Clone)]
pub enum DownloadTaskCommand {
    Pause,
    Cancel,
    Resume,
}

/// 任务集共享的轻量控制信号，替代每任务独立的 mpsc channel 与 RwLock
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlState {
    Running = 0,
    Paused = 1,
    Cancelled = 2,
}

impl ControlState {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Running,
            1 => Self::Paused,
            _ => Self::Cancelled,
        }
    }
}

pub(crate) struct TaskControl {
    state: AtomicU8,
    notify: Notify,
}

impl TaskControl {
    pub(crate) fn new() -> Self {
        Self {
            state: AtomicU8::new(ControlState::Running as u8),
            notify: Notify::new(),
        }
    }

    pub(crate) fn state(&self) -> ControlState {
        ControlState::from_u8(self.state.load(Ordering::Acquire))
    }

    pub(crate) fn pause(&self) {
        if self
            .state
            .compare_exchange(
                ControlState::Running as u8,
                ControlState::Paused as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.notify.notify_waiters();
        }
    }

    pub(crate) fn resume(&self) {
        if self
            .state
            .compare_exchange(
                ControlState::Paused as u8,
                ControlState::Running as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.notify.notify_waiters();
        }
    }

    pub(crate) fn cancel(&self) {
        self.state
            .store(ControlState::Cancelled as u8, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub(crate) async fn wait_for_pause_or_cancel(&self) -> ControlState {
        loop {
            let notified = self.notify.notified();
            let state = self.state();
            if state != ControlState::Running {
                return state;
            }
            notified.await;
        }
    }

    pub(crate) async fn wait_for_cancel(&self) {
        loop {
            let notified = self.notify.notified();
            if self.state() == ControlState::Cancelled {
                return;
            }
            notified.await;
        }
    }

    pub(crate) async fn wait_while_paused(&self) -> ControlState {
        loop {
            let notified = self.notify.notified();
            let state = self.state();
            if state != ControlState::Paused {
                return state;
            }
            notified.await;
        }
    }
}

type Callback = Box<dyn Fn() + Send + Sync>;

/// 仅在存在回调时才堆分配，避免数千个无回调资源任务白白占 64B 内联空间
#[derive(Default)]
struct TaskCallbacks {
    on_failed: Option<Callback>,
    on_finish: Option<Callback>,
    on_pause: Option<Callback>,
    on_cancel: Option<Callback>,
}

/// Download task info used for creating a task
pub struct TaskInfo {
    pub url: String,
    pub save_path: PathBuf,
    /// 预期文件大小，用于在任务开始前也计入总体进度；未知时为`None`
    pub expected_size: Option<u64>,
    /// 下载后的预期sha1；与`sha1_url`二选一，同时给出时以`sha1`为准
    pub sha1: Option<String>,
    /// 获取预期sha1的地址（maven风格的`<url>.sha1`），下载成功后获取并校验，
    /// 同时缓存到`<save_path>.sha1`，供之后的离线校验
    pub sha1_url: Option<String>,
    /// 镜像失败时的回退下载地址（如官方源）
    pub fallback_url: Option<String>,
    /// 镜像失败时的回退 sha1 地址
    pub fallback_sha1_url: Option<String>,
    pub on_failed: Option<Callback>,
    pub on_finish: Option<Callback>,
    pub on_pause: Option<Callback>,
    pub on_cancel: Option<Callback>,
}

impl TaskInfo {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        url: String,
        save_path: PathBuf,
        sha1: Option<String>,
        sha1_url: Option<String>,
        on_failed: Option<Callback>,
        on_finish: Option<Callback>,
        on_pause: Option<Callback>,
        on_cancel: Option<Callback>,
    ) -> Self {
        Self {
            url,
            save_path,
            expected_size: None,
            sha1,
            sha1_url,
            fallback_url: None,
            fallback_sha1_url: None,
            on_failed,
            on_finish,
            on_pause,
            on_cancel,
        }
    }
}

/// 下载任务
pub struct DownloadTask {
    client: Client,
    semaphore: Arc<Semaphore>,
    pub url: String,
    pub save_path: PathBuf,
    /// 预期文件大小（来自上层元数据），用于在任务开始前也计入总体进度
    pub expected_size: Option<u64>,
    /// 下载后的预期sha1；与`sha1_url`二选一，同时给出时以`sha1`为准
    pub sha1: Option<String>,
    /// 获取预期sha1的地址（maven风格的`<url>.sha1`），下载成功后获取并校验
    pub sha1_url: Option<String>,
    /// 镜像失败时的回退下载地址（如官方源）
    pub fallback_url: Option<String>,
    /// 镜像失败时的回退 sha1 地址
    pub fallback_sha1_url: Option<String>,
    /// 重试退避基础延迟
    pub retry_base_delay: Duration,
    status: AtomicU8,
    /// (downloaded_bytes, total_bytes), (0, 0) if never started, (downloaded, 0) if length is unknown
    pub progress: (AtomicU64, AtomicU64),
    /// Whether the task has ever started downloading
    started: AtomicBool,
    callbacks: Option<Box<TaskCallbacks>>,
    control: Arc<TaskControl>,
}

impl DownloadTask {
    pub fn new(url: String, save_path: PathBuf, client: Client, semaphore: Arc<Semaphore>) -> Self {
        Self::new_with_control(
            url,
            save_path,
            client,
            semaphore,
            Arc::new(TaskControl::new()),
        )
    }

    pub(crate) fn new_with_control(
        url: String,
        save_path: PathBuf,
        client: Client,
        semaphore: Arc<Semaphore>,
        control: Arc<TaskControl>,
    ) -> Self {
        DownloadTask {
            client,
            semaphore,
            url,
            save_path,
            expected_size: None,
            sha1: None,
            sha1_url: None,
            fallback_url: None,
            fallback_sha1_url: None,
            retry_base_delay: Duration::from_millis(500),
            started: AtomicBool::new(false),
            status: AtomicU8::new(DownloadTaskStatus::Pending as u8),
            progress: (AtomicU64::new(0), AtomicU64::new(0)),
            callbacks: None,
            control,
        }
    }

    pub fn status(&self) -> DownloadTaskStatus {
        DownloadTaskStatus::from_u8(self.status.load(Ordering::Acquire))
    }

    pub(crate) fn set_status(&self, status: DownloadTaskStatus) {
        self.status.store(status as u8, Ordering::Release);
    }

    fn callbacks_mut(&mut self) -> &mut TaskCallbacks {
        self.callbacks
            .get_or_insert_with(|| Box::new(TaskCallbacks::default()))
    }

    pub fn set_on_finish<F>(&mut self, callback: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.callbacks_mut().on_finish = Some(Box::new(callback));
    }

    pub fn set_on_pause<F>(&mut self, callback: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.callbacks_mut().on_pause = Some(Box::new(callback));
    }

    pub fn set_on_cancel<F>(&mut self, callback: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.callbacks_mut().on_cancel = Some(Box::new(callback));
    }

    pub fn set_on_failed<F>(&mut self, callback: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.callbacks_mut().on_failed = Some(Box::new(callback));
    }

    pub(crate) fn invoke_on_finish(&self) {
        if let Some(cb) = self.callbacks.as_deref().and_then(|c| c.on_finish.as_ref()) {
            cb();
        }
    }

    pub(crate) fn invoke_on_pause(&self) {
        if let Some(cb) = self.callbacks.as_deref().and_then(|c| c.on_pause.as_ref()) {
            cb();
        }
    }

    pub(crate) fn invoke_on_cancel(&self) {
        if let Some(cb) = self.callbacks.as_deref().and_then(|c| c.on_cancel.as_ref()) {
            cb();
        }
    }

    pub(crate) fn invoke_on_failed(&self) {
        if let Some(cb) = self.callbacks.as_deref().and_then(|c| c.on_failed.as_ref()) {
            cb();
        }
    }

    /// start the task
    /// the task may not start immediately due to the concurrency limit
    pub async fn start(&self) -> Result<(), DownloadTaskError> {
        if self.control.state() == ControlState::Cancelled {
            self.set_status(DownloadTaskStatus::Cancelled);
            self.invoke_on_cancel();
            return Ok(());
        }

        let permit = match self.semaphore.acquire().await {
            Ok(p) => p,
            Err(e) => {
                error!("Failed to acquire semaphore for {0}. Reason: {e}", self.url);

                self.set_status(DownloadTaskStatus::Failed);
                return Err(e.into());
            }
        };

        self.start_with_permit(permit).await
    }

    /// 持有并发许可后开始下载；由 `TaskSet` 调度器在获取许可后再构造此 Future，
    /// 避免尚未轮到的任务提前占用异步状态机内存。
    pub(crate) async fn start_with_permit(
        &self,
        permit: tokio::sync::SemaphorePermit<'_>,
    ) -> Result<(), DownloadTaskError> {
        info!(
            "created url={0} path={1}",
            self.url,
            self.save_path.display()
        );

        match self.control.state() {
            ControlState::Cancelled => {
                self.set_status(DownloadTaskStatus::Cancelled);
                self.invoke_on_cancel();
                return Ok(());
            }
            ControlState::Paused => {
                self.set_status(DownloadTaskStatus::Paused);
                self.invoke_on_pause();
                if self.control.wait_while_paused().await == ControlState::Cancelled {
                    self.set_status(DownloadTaskStatus::Cancelled);
                    self.invoke_on_cancel();
                    return Ok(());
                }
            }
            ControlState::Running => {}
        }

        self.started.store(true, Ordering::Relaxed);
        self.set_status(DownloadTaskStatus::Downloading);

        self.download(permit).await
    }

    async fn download(
        &self,
        _permit: tokio::sync::SemaphorePermit<'_>,
    ) -> Result<(), DownloadTaskError> {
        let mut targets: Vec<(&str, Option<&str>)> =
            vec![(self.url.as_str(), self.sha1_url.as_deref())];
        if let Some(fb) = self.fallback_url.as_deref()
            && !fb.is_empty()
            && fb != self.url
        {
            targets.push((fb, self.fallback_sha1_url.as_deref()));
        }

        let mut last_err: Option<DownloadTaskError> = None;
        for (idx, (target_url, target_sha1_url)) in targets.iter().enumerate() {
            let has_fallback = idx + 1 < targets.len();
            let fallback_sha1_url = if has_fallback {
                self.fallback_sha1_url.as_deref()
            } else {
                None
            };
            match self
                .i_download_url(target_url, *target_sha1_url, fallback_sha1_url)
                .await
            {
                Ok(true) => {
                    // Cancelled
                    return Ok(());
                }
                Ok(false) => {
                    self.invoke_on_finish();
                    self.set_status(DownloadTaskStatus::Completed);
                    info!("Finish downloading {target_url}");
                    return Ok(());
                }
                Err(e) => {
                    if self.control.state() == ControlState::Cancelled {
                        self.set_status(DownloadTaskStatus::Cancelled);
                        self.remove_incomplete().await;
                        self.invoke_on_cancel();
                        return Ok(());
                    }
                    if has_fallback {
                        warn!(
                            "Download failed from primary source ({e}); falling back to alternate source for {}",
                            self.save_path.display()
                        );
                        self.remove_invalid().await;
                        self.progress.0.store(0, Ordering::Relaxed);
                        self.progress.1.store(0, Ordering::Relaxed);
                        last_err = Some(e);
                        continue;
                    }
                    self.set_status(DownloadTaskStatus::Failed);
                    self.invoke_on_failed();
                    return Err(e);
                }
            }
        }

        let err = last_err.unwrap_or_else(|| DownloadTaskError::Failed("no download URL".into()));
        self.set_status(DownloadTaskStatus::Failed);
        self.invoke_on_failed();
        Err(err)
    }

    /// 下载单个目标 URL。返回 `Ok(true)` 表示已取消，`Ok(false)` 表示已完成。
    async fn i_download_url(
        &self,
        target_url: &str,
        target_sha1_url: Option<&str>,
        fallback_sha1_url: Option<&str>,
    ) -> Result<bool, DownloadTaskError> {
        const MAX_INITIAL_RETRIES: u8 = 3;
        let downloaded = self.progress.0.load(Ordering::Relaxed);
        let range = if downloaded != 0 {
            format!("bytes={downloaded}-")
        } else {
            "bytes=0-".to_string()
        };

        let mut response = None;
        let mut last_error = String::new();
        for attempt in 0..=MAX_INITIAL_RETRIES {
            let send_fut = self
                .client
                .get(target_url)
                .header(reqwest::header::RANGE, &range)
                .send();
            let result = tokio::select! {
                biased;
                _ = self.control.wait_for_cancel() => {
                    self.set_status(DownloadTaskStatus::Cancelled);
                    info!("Cancelled downloading {target_url}");
                    self.invoke_on_cancel();
                    return Ok(true);
                }
                res = send_fut => res,
            };

            match result {
                Ok(res) if res.status().is_success() => {
                    response = Some(res);
                    break;
                }
                Ok(res) => {
                    let status = res.status();
                    if is_retryable_status(status) && attempt < MAX_INITIAL_RETRIES {
                        warn!(
                            "Retryable status {status} for {target_url} (attempt {}/{MAX_INITIAL_RETRIES})",
                            attempt + 1
                        );
                        last_error = format!("HTTP {status}");
                    } else {
                        error!("Unexpected status {status} for {target_url}");
                        if is_retryable_status(status) {
                            return Err(DownloadTaskError::RetriesExhausted(format!(
                                "HTTP {status}"
                            )));
                        }
                        // 镜像缺文件时会返回 404 等错误页，不能把错误页当作文件内容写入
                        return Err(DownloadTaskError::HttpStatus(status));
                    }
                }
                Err(e) => {
                    let safe_err = e.without_url();
                    if is_retryable_error(&safe_err) && attempt < MAX_INITIAL_RETRIES {
                        warn!(
                            "Transient request error for {target_url} (attempt {}/{MAX_INITIAL_RETRIES}): {safe_err}",
                            attempt + 1
                        );
                        last_error = safe_err.to_string();
                    } else if is_retryable_error(&safe_err) {
                        error!("Failed to get response for {target_url} after retries: {safe_err}");
                        return Err(DownloadTaskError::RetriesExhausted(safe_err.to_string()));
                    } else {
                        error!("Failed to get response for {target_url}. Reason: {safe_err}");
                        return Err(DownloadTaskError::Request(safe_err));
                    }
                }
            }

            let delay = self.retry_base_delay.saturating_mul(1u32 << attempt.min(6));
            tokio::select! {
                biased;
                _ = self.control.wait_for_cancel() => {
                    self.set_status(DownloadTaskStatus::Cancelled);
                    info!("Cancelled downloading {target_url}");
                    self.invoke_on_cancel();
                    return Ok(true);
                }
                _ = tokio::time::sleep(delay) => {}
            }
        }

        let Some(response) = response else {
            return Err(DownloadTaskError::RetriesExhausted(last_error));
        };

        let content_length = response.content_length();
        let file = {
            let mut opts = tokio::fs::OpenOptions::new();
            opts.create(true);
            if downloaded == 0 {
                opts.write(true).truncate(true);
            } else {
                opts.append(true);
            }
            match opts.open(&self.save_path).await {
                Ok(file) => file,
                Err(e) => {
                    error!("Failed to open {0}. Reason: {e}", self.save_path.display());
                    return Err(e.into());
                }
            }
        };
        // 按响应长度限制写缓冲大小，避免成千上万个小资源文件各自占满大缓冲区
        let buf_cap = content_length
            .map(|len| (len as usize).clamp(MIN_WRITE_BUF, MAX_WRITE_BUF))
            .unwrap_or(MAX_WRITE_BUF);
        let mut file = BufWriter::with_capacity(buf_cap, file);

        let (d, t) = (
            self.progress.0.load(Ordering::Relaxed),
            self.progress.1.load(Ordering::Relaxed),
        );
        if t == 0 && d == 0 {
            // initialize download
            if let Some(total_bytes) = content_length {
                self.progress.0.store(0, Ordering::Relaxed);
                self.progress.1.store(total_bytes, Ordering::Relaxed);
            } else {
                warn!("Failed to get content length for {target_url}");
                // calculate the total size while downloading, but keep the total bytes as 0 to indicate that it's still downloading and the progress is unknown.
            }
        }

        // 从 0 开始且需要校验时在流式写入期间同步计算 sha1，省去完成后重读磁盘与额外缓冲
        let mut hasher =
            (downloaded == 0 && (self.sha1.is_some() || target_sha1_url.is_some())).then(Sha1::new);

        let mut stream = response.bytes_stream();

        info!("Start downloading {target_url}");

        let mut attempts: u8 = 0;
        // update progress every 256KB
        let mut c = 0;

        loop {
            let chunk = tokio::select! {
                biased;
                state = self.control.wait_for_pause_or_cancel() => {
                    match state {
                        ControlState::Paused => {
                            if let Err(e) = file.flush().await {
                                warn!(
                                    "Failed to flush {0} on pause. Reason: {e}",
                                    self.save_path.display()
                                );
                            }
                            self.set_status(DownloadTaskStatus::Paused);
                            info!("Paused {target_url}");
                            self.invoke_on_pause();

                            if self.control.wait_while_paused().await == ControlState::Cancelled {
                                self.set_status(DownloadTaskStatus::Cancelled);
                                info!("Cancelled downloading {target_url}");
                                drop(file);
                                self.remove_incomplete().await;
                                self.invoke_on_cancel();
                                return Ok(true);
                            }
                            self.set_status(DownloadTaskStatus::Downloading);
                            info!("Resumed {target_url}");
                            continue;
                        }
                        ControlState::Cancelled => {
                            self.set_status(DownloadTaskStatus::Cancelled);
                            info!("Cancelled downloading {target_url}");
                            drop(file);
                            self.remove_incomplete().await;
                            self.invoke_on_cancel();
                            return Ok(true);
                        }
                        ControlState::Running => continue,
                    }
                }
                chunk = stream.next() => match chunk {
                    Some(chunk) => chunk,
                    None => break,
                }
            };

            match chunk {
                Ok(chunk) => {
                    attempts = 0;

                    if let Err(e) = file.write_all(&chunk).await {
                        error!(
                            "Failed to write chunk to {0}. Reason: {e}",
                            self.save_path.display()
                        );
                        drop(file);
                        self.remove_incomplete().await;
                        return Err(e.into());
                    }

                    if let Some(h) = &mut hasher {
                        h.update(&chunk);
                    }

                    c += chunk.len() as u64;
                    if c >= 256 * 1024 {
                        self.progress.0.fetch_add(c, Ordering::Relaxed);
                        c = 0;
                    }
                }
                Err(e) => {
                    warn!(
                        "Failed to read response of {target_url}. Reason: {}",
                        e.without_url()
                    );
                    self.progress.0.fetch_add(c, Ordering::Relaxed);
                    c = 0;
                    // 重连路径回退到落盘后读文件计算 sha1，确保与最终文件内容一致
                    hasher = None;
                    match self
                        .i_reconnect(&self.client, target_url, &mut file, &mut attempts)
                        .await
                    {
                        Ok(Some(res)) => stream = res.bytes_stream(),
                        Ok(None) => {
                            self.set_status(DownloadTaskStatus::Cancelled);
                            drop(file);
                            self.remove_incomplete().await;
                            self.invoke_on_cancel();
                            return Ok(true);
                        }
                        Err(e) => {
                            drop(file);
                            self.remove_invalid().await;
                            return Err(e);
                        }
                    }
                }
            }
        }
        self.progress.0.fetch_add(c, Ordering::Relaxed);
        // 完成后以实际写入大小为准：响应没有 content-length 时总量仍是 0，
        // 按大小统计的进度会一直停在估算值；有值时也是为了修正不准确的长度。
        let downloaded = self.progress.0.load(Ordering::Relaxed);
        self.progress.1.store(downloaded, Ordering::Relaxed);

        if let Err(e) = file.flush().await {
            error!("Failed to flush {0}. Reason: {e}", self.save_path.display());
            drop(file);
            self.remove_invalid().await;
            return Err(e.into());
        }
        drop(file);

        let inline_sha1 = hasher.map(|h| to_hex(&h.finalize()));
        self.verify(inline_sha1, target_sha1_url, fallback_sha1_url)
            .await?;
        Ok(false)
    }

    /// 校验下载完成的文件内容，不一致时删除文件并报错（磁盘上不留下坏文件）
    ///
    /// 预期sha1优先取`sha1`；只有`sha1_url`时从该地址获取（获取失败则跳过校验），
    /// 并把获取到的sha1缓存到`<save_path>.sha1`，供之后的离线校验。
    async fn verify(
        &self,
        inline_sha1: Option<String>,
        target_sha1_url: Option<&str>,
        fallback_sha1_url: Option<&str>,
    ) -> Result<(), DownloadTaskError> {
        let expected = if let Some(sha1) = &self.sha1 {
            sha1.clone()
        } else if let Some(url) = target_sha1_url {
            let mut fetched = fetch_sha1(&self.client, url, self.retry_base_delay).await;
            if fetched.is_none()
                && let Some(fb_url) = fallback_sha1_url
                && fb_url != url
            {
                fetched = fetch_sha1(&self.client, fb_url, self.retry_base_delay).await;
            }
            match fetched {
                Some(sha1) => {
                    let mut cache_path = self.save_path.clone().into_os_string();
                    cache_path.push(".sha1");
                    let cache_path = PathBuf::from(cache_path);
                    if let Err(e) = tokio::fs::write(&cache_path, &sha1).await {
                        warn!(
                            "Failed to cache sha1 of {}. Reason: {e}",
                            self.save_path.display()
                        );
                    }
                    sha1
                }
                None => {
                    warn!(
                        "Failed to get sha1 of {0} from {1}, skip verification",
                        self.save_path.display(),
                        url
                    );
                    return Ok(());
                }
            }
        } else {
            return Ok(());
        };

        let actual = match inline_sha1 {
            Some(actual) => actual,
            None => {
                let path = self.save_path.clone();
                match tokio::task::spawn_blocking(move || sha1_file_blocking(&path))
                    .await
                    .map_err(std::io::Error::other)
                    .and_then(|res| res)
                {
                    Ok(actual) => actual,
                    Err(e) => {
                        error!("Failed to hash {0}. Reason: {e}", self.save_path.display());
                        self.remove_invalid().await;
                        return Err(DownloadTaskError::Failed(format!(
                            "Failed to hash {}: {e}",
                            self.save_path.display()
                        )));
                    }
                }
            }
        };
        if actual.eq_ignore_ascii_case(&expected) {
            return Ok(());
        }

        error!(
            "sha1 mismatch for {0}: expected {expected}, got {actual}",
            self.save_path.display()
        );
        self.remove_invalid().await;
        Err(DownloadTaskError::Sha1Mismatch {
            path: self.save_path.clone(),
            expected,
            actual,
        })
    }

    /// 读取中断后重新请求剩余部分；返回 `Ok(None)` 表示已取消。
    async fn i_reconnect(
        &self,
        client: &Client,
        target_url: &str,
        file: &mut BufWriter<tokio::fs::File>,
        attempts: &mut u8,
    ) -> Result<Option<reqwest::Response>, DownloadTaskError> {
        let mut last_error = String::new();
        while *attempts < 3 {
            let delay = self
                .retry_base_delay
                .saturating_mul(1u32 << (*attempts).min(6));
            *attempts += 1;
            tokio::select! {
                biased;
                _ = self.control.wait_for_cancel() => return Ok(None),
                _ = tokio::time::sleep(delay) => {}
            }

            let downloaded = self.progress.0.load(Ordering::Relaxed);
            let res = match client
                .get(target_url)
                .header(reqwest::header::RANGE, format!("bytes={downloaded}-"))
                .send()
                .await
            {
                Ok(res) => res,
                Err(e) => {
                    let safe_err = e.without_url();
                    error!("Failed to get response for {target_url}. Reason: {safe_err}");
                    last_error = safe_err.to_string();
                    continue;
                }
            };
            if !res.status().is_success() {
                warn!("Unexpected status {} for {target_url}", res.status());
                last_error = format!("HTTP {}", res.status());
                continue;
            }

            // 服务端未按 206 断点续传时，清空已写内容并从头开始
            if downloaded != 0 && res.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                warn!(
                    "Server returned {} instead of 206 for {target_url}, restarting from byte 0",
                    res.status(),
                );
                file.flush().await?;
                file.get_mut().set_len(0).await?;
                self.progress.0.store(0, Ordering::Relaxed);
            }
            return Ok(Some(res));
        }
        Err(DownloadTaskError::RetriesExhausted(last_error))
    }

    /// 删除未完成的文件，删除失败只记录日志
    async fn remove_incomplete(&self) {
        if let Err(e) = tokio::fs::remove_file(&self.save_path).await {
            error!(
                "Failed to remove incompleted file {0}. Reason: {e}",
                self.save_path.display()
            );
        }
    }

    /// 删除校验失败的文件，删除失败只记录日志
    async fn remove_invalid(&self) {
        if let Err(e) = tokio::fs::remove_file(&self.save_path).await {
            warn!(
                "Failed to remove the invalid file {0}. Reason: {e}",
                self.save_path.display()
            );
        }
    }

    pub fn try_cancel(&self) -> Result<(), DownloadTaskError> {
        self.control.cancel();
        if !self.started.load(Ordering::Relaxed) {
            let status = self.status();
            if matches!(
                status,
                DownloadTaskStatus::Pending | DownloadTaskStatus::Paused
            ) {
                self.set_status(DownloadTaskStatus::Cancelled);
                self.invoke_on_cancel();
            }
        }
        Ok(())
    }

    pub fn try_pause(&self) -> Result<(), DownloadTaskError> {
        self.control.pause();
        if !self.started.load(Ordering::Relaxed) && self.status() == DownloadTaskStatus::Pending {
            self.set_status(DownloadTaskStatus::Paused);
            self.invoke_on_pause();
        }
        Ok(())
    }

    pub fn try_resume(&self) -> Result<(), DownloadTaskError> {
        if !self.started.load(Ordering::Relaxed) && self.status() == DownloadTaskStatus::Paused {
            self.set_status(DownloadTaskStatus::Pending);
        }
        self.control.resume();
        Ok(())
    }

    /// Whether the task has ever started downloading
    pub fn is_started(&self) -> bool {
        self.started.load(Ordering::Relaxed)
    }
}

fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::REQUEST_TIMEOUT
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error()
}

fn is_retryable_error(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request() || err.is_body()
}

/// 从maven风格的`<url>.sha1`获取哈希，网络错误或瞬时服务端错误时退避重试
async fn fetch_sha1(client: &Client, url: &str, base_delay: Duration) -> Option<String> {
    let mut attempts: u8 = 0;
    loop {
        match client.get(url).send().await {
            Ok(res) if !res.status().is_success() => {
                let status = res.status();
                if is_retryable_status(status) && attempts < 3 {
                    attempts += 1;
                    tokio::time::sleep(base_delay.saturating_mul(1u32 << (attempts - 1))).await;
                    continue;
                }
                // 镜像不提供 sha1 文件时返回 404 等错误页，按取不到摘要处理
                warn!("Failed to get sha1 file {url}. Status: {status}");
                return None;
            }
            Ok(res) => match res.text().await {
                Ok(text) => return parse_sha1(&text),
                Err(e) => {
                    warn!(
                        "Failed to read sha1 file {url}. Reason: {}",
                        e.without_url()
                    );
                    return None;
                }
            },
            Err(e) => {
                if attempts >= 3 {
                    warn!("Failed to get sha1 file {url}. Reason: {}", e.without_url());
                    return None;
                }
                attempts += 1;
                tokio::time::sleep(base_delay.saturating_mul(1u32 << (attempts - 1))).await;
            }
        }
    }
}

/// 解析sha1文件内容，取第一个合法的40位十六进制串（maven的sha1文件有时带文件名）
fn parse_sha1(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|t| t.len() == 40 && t.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_lowercase)
}

/// 同步计算文件的sha1（小写十六进制）
fn sha1_file_blocking(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; SHA1_READ_BUF];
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

/// 字节序列转小写十六进制
fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
