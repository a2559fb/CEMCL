use dashmap::DashMap;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::{Semaphore, broadcast},
    task::JoinHandle,
};

use super::{
    task::{DownloadTaskError, TaskInfo},
    taskset::{TaskSet, TaskSetStatus},
};

/// Status of a task set, broadcast to the upper layer
#[derive(Clone, Debug)]
pub struct TaskSetStatusInfo {
    pub id: String,
    /// Status based on the total file size
    pub status: TaskSetStatus,
    /// Status based on the number of completed tasks
    pub status_by_number: TaskSetStatus,
    /// (downloaded_bytes, total_bytes)
    pub progress: (u64, u64),
}

impl TaskSetStatusInfo {
    pub fn new(
        id: String,
        status: TaskSetStatus,
        status_by_number: TaskSetStatus,
        progress: (u64, u64),
    ) -> Self {
        Self {
            id,
            status,
            status_by_number,
            progress,
        }
    }
}

#[derive(Debug)]
pub enum DownloadManagerError {
    TaskSetNotFound,
    // same as task error
    Cancelled,
    ClientError(Option<String>),
    Disconnected,
    Failed(Option<String>),
    LockError(Option<String>),
    SemaphoreError(Option<String>),
    SendError,
    RecvError,
}

impl From<DownloadTaskError> for DownloadManagerError {
    fn from(value: DownloadTaskError) -> Self {
        match value {
            DownloadTaskError::Cancelled => DownloadManagerError::Cancelled,
            DownloadTaskError::ClientError(s) => DownloadManagerError::ClientError(s),
            DownloadTaskError::Disconnected => DownloadManagerError::Disconnected,
            DownloadTaskError::Failed(s) => DownloadManagerError::Failed(s),
            DownloadTaskError::LockError(s) => DownloadManagerError::LockError(s),
            DownloadTaskError::SemaphoreError(s) => DownloadManagerError::SemaphoreError(s),
            DownloadTaskError::SendError => DownloadManagerError::SendError,
            DownloadTaskError::RecvError => DownloadManagerError::RecvError,
        }
    }
}

impl std::fmt::Display for DownloadManagerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadManagerError::TaskSetNotFound => write!(f, "Task set not found"),
            DownloadManagerError::Cancelled => write!(f, "Download was cancelled"),
            DownloadManagerError::ClientError(reason) => {
                if let Some(reason) = reason {
                    write!(f, "Client error: {reason}")
                } else {
                    write!(f, "Client error")
                }
            }
            DownloadManagerError::Disconnected => write!(f, "Download task disconnected"),
            DownloadManagerError::Failed(reason) => {
                if let Some(reason) = reason {
                    write!(f, "Download failed: {reason}")
                } else {
                    write!(f, "Download failed")
                }
            }
            DownloadManagerError::LockError(e) => {
                if let Some(reason) = e {
                    write!(f, "Lock error: {reason}")
                } else {
                    write!(f, "Lock error")
                }
            }
            DownloadManagerError::SemaphoreError(e) => {
                if let Some(reason) = e {
                    write!(f, "Semaphore error: {reason}")
                } else {
                    write!(f, "Semaphore error")
                }
            }
            DownloadManagerError::SendError => write!(f, "Failed to send command to download task"),
            DownloadManagerError::RecvError => write!(f, "Failed to receive command"),
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub concurrency: u32,
    pub mirrors: HashMap<String, String>,
}

pub struct DownloadManager {
    client: reqwest::Client,
    semaphore: Arc<Semaphore>,
    tasks: Arc<DashMap<String, Arc<TaskSet>>>,
    config: Config,
    broadcast_sender: broadcast::Sender<TaskSetStatusInfo>,
}

impl DownloadManager {
    pub fn new(config: Config) -> Self {
        let (broadcast_sender, _) = broadcast::channel(64);
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        let manager = Self {
            client,
            semaphore: Arc::new(Semaphore::new(config.concurrency.max(1) as usize)),
            tasks: Arc::new(DashMap::new()),
            config,
            broadcast_sender,
        };
        manager.start_broadcast();
        manager
    }

    /// Subscribe to the task set status broadcast
    pub fn subscribe(&self) -> broadcast::Receiver<TaskSetStatusInfo> {
        self.broadcast_sender.subscribe()
    }

    /// Broadcast the status of all task sets periodically
    fn start_broadcast(&self) {
        let tasks = self.tasks.clone();
        let sender = self.broadcast_sender.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(500));
            loop {
                interval.tick().await;
                for entry in tasks.iter() {
                    let id = entry.key().clone();
                    let (status, status_by_number, progress) = entry.value().snapshot();
                    if sender
                        .send(TaskSetStatusInfo::new(
                            id,
                            status,
                            status_by_number,
                            progress,
                        ))
                        .is_err()
                    {
                        // No receiver, stop broadcasting
                        return;
                    }
                }
            }
        });
    }

    pub fn add_taskset(&self, id: String, tasks: Vec<TaskInfo>) {
        let patterns: Vec<(String, &String)> = self
            .config
            .mirrors
            .iter()
            .map(|(k, v)| (format!("{{{k}}}"), v))
            .collect();
        let task_set = TaskSet::new(
            self.client.clone(),
            tasks
                .into_iter()
                .map(|mut v| {
                    for (k, mirror) in &patterns {
                        v.url = v.url.replace(k, mirror);
                        if let Some(url) = &mut v.sha1_url {
                            *url = url.replace(k, mirror);
                        }
                    }
                    v
                })
                .collect(),
            self.semaphore.clone(),
        );
        self.tasks.insert(id, Arc::new(task_set));
    }

    pub fn start_taskset(
        &self,
        id: String,
    ) -> Result<JoinHandle<Result<(), DownloadTaskError>>, DownloadManagerError> {
        let task_set = self
            .tasks
            .get(id.as_str())
            .map(|r| r.value().clone())
            .ok_or(DownloadManagerError::TaskSetNotFound)?;

        Ok(tokio::spawn(async move { task_set.start().await }))
    }

    pub fn cancel_taskset(&self, id: String) -> JoinHandle<Result<(), DownloadManagerError>> {
        let task_set = self.tasks.get(id.as_str()).map(|r| r.value().clone());
        tokio::spawn(async move {
            if let Some(task_set) = task_set {
                task_set.cancel().await.map_err(DownloadManagerError::from)
            } else {
                Err(DownloadManagerError::TaskSetNotFound)
            }
        })
    }

    pub fn get_config(&self) -> &Config {
        &self.config
    }

    pub fn set_config(&mut self, config: Config) {
        let old = self.config.concurrency.max(1) as usize;
        let new = config.concurrency.max(1) as usize;
        if new > old {
            self.semaphore.add_permits(new - old);
        } else if new < old {
            let diff = old - new;
            let forgotten = self.semaphore.forget_permits(diff);
            let rem = diff - forgotten;
            if rem > 0 {
                let semaphore = self.semaphore.clone();
                tokio::spawn(async move {
                    if let Ok(permit) = semaphore.acquire_many_owned(rem as u32).await {
                        permit.forget();
                    }
                });
            }
        }
        self.config = config;
    }

    pub fn pause_taskset(&self, id: String) -> JoinHandle<Result<(), DownloadManagerError>> {
        let task_set = self.tasks.get(id.as_str()).map(|r| r.value().clone());
        tokio::spawn(async move {
            if let Some(task_set) = task_set {
                task_set.pause().await.map_err(DownloadManagerError::from)
            } else {
                Err(DownloadManagerError::TaskSetNotFound)
            }
        })
    }

    pub fn resume_taskset(&self, id: String) -> JoinHandle<Result<(), DownloadManagerError>> {
        let task_set = self.tasks.get(id.as_str()).map(|r| r.value().clone());
        tokio::spawn(async move {
            if let Some(task_set) = task_set {
                task_set.resume().await.map_err(DownloadManagerError::from)
            } else {
                Err(DownloadManagerError::TaskSetNotFound)
            }
        })
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            concurrency: 10,
            mirrors: HashMap::new(),
        }
    }
}
