use futures::stream::{FuturesUnordered, StreamExt};
use log::{error, warn};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Semaphore;

use super::task::{
    ControlState, DownloadTask, DownloadTaskError, DownloadTaskStatus, TaskControl, TaskInfo,
};

#[derive(Clone, Debug)]
pub enum TaskSetStatus {
    Pending(u64),
    Downloading(u64, u64),
    Paused(u64, u64),
    Completed(u64),
    Cancelled,
    Failed,
}

impl TaskSetStatus {
    pub(crate) fn is_terminal(&self) -> bool {
        matches!(
            self,
            TaskSetStatus::Completed(_) | TaskSetStatus::Cancelled | TaskSetStatus::Failed
        )
    }
}

struct RunningGuard<'a>(&'a AtomicBool);

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct TaskSet {
    tasks: Vec<DownloadTask>,
    semaphore: Arc<Semaphore>,
    control: Arc<TaskControl>,
    running: AtomicBool,
}

impl TaskSet {
    pub fn new(
        client: reqwest::Client,
        tasks_info: Vec<TaskInfo>,
        semaphore: Arc<Semaphore>,
    ) -> Self {
        let control = Arc::new(TaskControl::new());
        let mut seen = HashSet::<PathBuf>::with_capacity(tasks_info.len());
        let tasks = tasks_info
            .into_iter()
            .filter(|info| {
                let unique = seen.insert(info.save_path.clone());
                if !unique {
                    warn!(
                        "Duplicate download target {}, skipping {}",
                        info.save_path.display(),
                        info.url
                    );
                }
                unique
            })
            .map(|info| {
                let mut task = DownloadTask::new_with_control(
                    info.url,
                    info.save_path,
                    client.clone(),
                    semaphore.clone(),
                    control.clone(),
                );
                task.expected_size = info.expected_size;
                task.sha1 = info.sha1;
                task.sha1_url = info.sha1_url;
                task.fallback_url = info.fallback_url;
                task.fallback_sha1_url = info.fallback_sha1_url;
                if let Some(f) = info.on_cancel {
                    task.set_on_cancel(f);
                }
                if let Some(f) = info.on_finish {
                    task.set_on_finish(f);
                }
                if let Some(f) = info.on_pause {
                    task.set_on_pause(f);
                }
                if let Some(f) = info.on_failed {
                    task.set_on_failed(f);
                }
                task
            })
            .collect();
        Self {
            tasks,
            semaphore,
            control,
            running: AtomicBool::new(false),
        }
    }

    pub(crate) fn writes_under(&self, path: &std::path::Path) -> bool {
        self.tasks
            .iter()
            .any(|task| task.save_path.starts_with(path))
    }

    /// 一次遍历汇总按大小的状态、按数量的状态以及字节进度
    pub fn snapshot(&self) -> (TaskSetStatus, TaskSetStatus, (u64, u64)) {
        const UNKNOWN_TASK_SIZE_ESTIMATE: u64 = 1024 * 1024;

        let mut pending = false;
        let mut downloading = false;
        let mut paused = false;
        let mut terminal: Option<TaskSetStatus> = None;

        let mut size_downloaded = 0;
        let mut size_total = 0;
        let mut num_completed = 0;
        let mut num_total = 0;
        let mut est_downloaded = 0;
        let mut est_total = 0;

        for task in &self.tasks {
            let (d, t) = (
                task.progress.0.load(Ordering::Relaxed),
                task.progress.1.load(Ordering::Relaxed),
            );
            let status = task.status();

            if t != 0 {
                size_downloaded += d;
                size_total += t;
                est_total += t.max(d);
            } else {
                size_total += 1;
                if status == DownloadTaskStatus::Completed {
                    size_downloaded += 1;
                }
                let size = task.expected_size.unwrap_or(UNKNOWN_TASK_SIZE_ESTIMATE);
                est_total += size.max(d);
            }
            est_downloaded += d;

            num_total += 1;
            match status {
                DownloadTaskStatus::Pending => pending = true,
                DownloadTaskStatus::Downloading => downloading = true,
                DownloadTaskStatus::Paused => paused = true,
                DownloadTaskStatus::Completed => num_completed += 1,
                DownloadTaskStatus::Failed => {
                    if terminal.is_none() {
                        terminal = Some(TaskSetStatus::Failed);
                    }
                }
                DownloadTaskStatus::Cancelled => {
                    if terminal.is_none() {
                        terminal = Some(TaskSetStatus::Cancelled);
                    }
                }
            }
        }

        if let Some(term) = terminal {
            return (term.clone(), term, (est_downloaded, est_total));
        }

        let status = if paused {
            // Although tasks in the same taskset are designed to be paused together, we still need to consider unexpected cases.
            TaskSetStatus::Paused(size_downloaded, size_total)
        } else if downloading {
            // If some are downloading while others are pending, it may be due to semaphore limits.
            TaskSetStatus::Downloading(size_downloaded, size_total)
        } else if pending {
            // It means all the tasks are pending
            TaskSetStatus::Pending(size_total)
        } else {
            // If failed or cancelled, the function should have returned.
            TaskSetStatus::Completed(size_downloaded)
        };

        let status_by_number = if paused {
            TaskSetStatus::Paused(num_completed, num_total)
        } else if downloading {
            TaskSetStatus::Downloading(num_completed, num_total)
        } else if pending {
            TaskSetStatus::Pending(num_total)
        } else {
            TaskSetStatus::Completed(num_completed)
        };

        (status, status_by_number, (est_downloaded, est_total))
    }

    pub fn get_status(&self) -> TaskSetStatus {
        self.snapshot().0
    }

    pub fn get_status_by_number(&self) -> TaskSetStatus {
        self.snapshot().1
    }

    /// Get the progress of the task set based on the total file size.
    /// Returns (downloaded_bytes, total_bytes).
    ///
    /// Pending tasks have no measured size yet; use their expected size from the
    /// upstream metadata so the total does not grow while downloads are in flight
    /// (which would make the progress jump backwards). Unknown sizes fall back to
    /// a rough per-file estimate, only for display purposes.
    pub fn get_progress(&self) -> (u64, u64) {
        self.snapshot().2
    }

    pub async fn start(&self) -> Result<(), DownloadTaskError> {
        self.run_pending().await
    }

    /// 先获取信号量许可再构造单任务下载 Future，任意时刻内存中只存在不超过并发上限个
    /// 活跃状态机，避免上千个资源文件通过 `join_all` 一次性膨胀堆内存。
    async fn run_pending(&self) -> Result<(), DownloadTaskError> {
        if self
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(());
        }
        let _guard = RunningGuard(&self.running);

        let mut in_flight = FuturesUnordered::new();
        let mut next_idx = 0usize;
        let mut first_err: Option<DownloadTaskError> = None;

        loop {
            match self.control.state() {
                ControlState::Cancelled => {
                    self.mark_remaining_cancelled(next_idx);
                    while let Some(result) = in_flight.next().await {
                        if let Err(e) = result {
                            error!("Failed to complete download task: {e}");
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                        }
                    }
                    break;
                }
                ControlState::Paused => {
                    self.mark_remaining_paused(next_idx);
                    tokio::select! {
                        biased;
                        _ = self.control.wait_while_paused() => {}
                        Some(result) = in_flight.next(), if !in_flight.is_empty() => {
                            if let Err(e) = result {
                                error!("Failed to complete download task: {e}");
                                if first_err.is_none() {
                                    first_err = Some(e);
                                }
                            }
                        }
                    }
                    continue;
                }
                ControlState::Running => {}
            }

            while next_idx < self.tasks.len() && !Self::is_runnable(&self.tasks[next_idx]) {
                next_idx += 1;
            }

            if next_idx >= self.tasks.len() {
                if in_flight.is_empty() {
                    break;
                }
                if let Some(result) = in_flight.next().await
                    && let Err(e) = result
                {
                    error!("Failed to complete download task: {e}");
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                continue;
            }

            tokio::select! {
                biased;
                _ = self.control.wait_for_pause_or_cancel() => {}
                Some(result) = in_flight.next(), if !in_flight.is_empty() => {
                    if let Err(e) = result {
                        error!("Failed to complete download task: {e}");
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
                permit = self.semaphore.acquire() => {
                    match permit {
                        Ok(permit) => {
                            if self.control.state() != ControlState::Running {
                                drop(permit);
                                continue;
                            }
                            let task = &self.tasks[next_idx];
                            next_idx += 1;
                            in_flight.push(task.start_with_permit(permit));
                        }
                        Err(e) => {
                            let task = &self.tasks[next_idx];
                            error!("Failed to acquire semaphore for {}. Reason: {e}", task.url);
                            task.set_status(DownloadTaskStatus::Failed);
                            task.invoke_on_failed();
                            if first_err.is_none() {
                                first_err = Some(e.into());
                            }
                            break;
                        }
                    }
                }
            }
        }

        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn is_runnable(task: &DownloadTask) -> bool {
        matches!(
            (task.status(), task.is_started()),
            (DownloadTaskStatus::Pending, false) | (DownloadTaskStatus::Paused, false)
        )
    }

    fn mark_remaining_paused(&self, from: usize) {
        for task in &self.tasks[from..] {
            if !task.is_started() && task.status() == DownloadTaskStatus::Pending {
                task.set_status(DownloadTaskStatus::Paused);
                task.invoke_on_pause();
            }
        }
    }

    fn mark_remaining_cancelled(&self, from: usize) {
        for task in &self.tasks[from..] {
            if !task.is_started()
                && matches!(
                    task.status(),
                    DownloadTaskStatus::Pending | DownloadTaskStatus::Paused
                )
            {
                task.set_status(DownloadTaskStatus::Cancelled);
                task.invoke_on_cancel();
            }
        }
    }

    pub async fn pause(&self) -> Result<(), DownloadTaskError> {
        self.control.pause();
        self.mark_remaining_paused(0);
        Ok(())
    }

    pub async fn cancel(&self) -> Result<(), DownloadTaskError> {
        self.control.cancel();
        self.mark_remaining_cancelled(0);
        Ok(())
    }

    pub async fn resume(&self) -> Result<(), DownloadTaskError> {
        // 尚未启动的暂停任务复位为 Pending，避免恢复瞬间快照仍被它们判定为 Paused
        for task in &self.tasks {
            if !task.is_started() && task.status() == DownloadTaskStatus::Paused {
                task.set_status(DownloadTaskStatus::Pending);
            }
        }
        self.control.resume();
        self.run_pending().await
    }
}
