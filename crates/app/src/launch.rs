//! 启动游戏：登录刷新、非阻塞下载编排、进程监控与异常日志诊断

use downloader::TaskSetStatusInfo;
use frontend::{MsgID, UIUpdate, home};
use log::{error, info, warn};
use mc::launch::{LaunchOptions, get_launch_command_with_options};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    oneshot,
};

use crate::{
    LauncherError, account::AccountManager, config::ConfigManager, game::GameManager,
    java::JavaManager, tasks::TaskManager, ui::UiSender,
};

/// 保留最近的游戏输出行数，供崩溃诊断弹窗展示
const MAX_TAIL_LINES: usize = 40;
/// 崩溃详情中日志文本的最大字符数，防止弹窗内容过长
const MAX_TAIL_CHARS: usize = 4000;

/// 游戏进程退出事件
pub struct GameExitEvent {
    pub version: String,
    pub code: Option<i32>,
    pub tail_logs: String,
    pub killed_by_user: bool,
}

/// 等待启动前下载完成的待启动上下文
struct PendingLaunch {
    id: String,
    game_dir: PathBuf,
    command: Command,
    last_progress: f32,
    close_after_launch: bool,
}

/// 运行中的游戏进程句柄
struct RunningGame {
    game_dir: PathBuf,
    kill_tx: Option<oneshot::Sender<()>>,
}

pub struct LaunchManager {
    ui: UiSender,
    pending: Option<PendingLaunch>,
    running: Option<RunningGame>,
    exit_tx: UnboundedSender<GameExitEvent>,
    exit_rx: Option<UnboundedReceiver<GameExitEvent>>,
}

impl LaunchManager {
    pub fn new(ui: UiSender) -> Self {
        let (exit_tx, exit_rx) = unbounded_channel();
        Self {
            ui,
            pending: None,
            running: None,
            exit_tx,
            exit_rx: Some(exit_rx),
        }
    }

    pub fn take_exit_receiver(&mut self) -> Option<UnboundedReceiver<GameExitEvent>> {
        self.exit_rx.take()
    }

    pub fn uses_dir(&self, dir: &std::path::Path) -> bool {
        self.pending.as_ref().is_some_and(|p| p.game_dir == dir)
            || self.running.as_ref().is_some_and(|r| r.game_dir == dir)
    }

    pub async fn start(
        &mut self,
        acc_index: u32,
        ver_index: u32,
        accounts: &mut AccountManager,
        games: &mut GameManager,
        java: &JavaManager,
        config: &ConfigManager,
        tasks: &mut TaskManager,
    ) -> Result<(), LauncherError> {
        if self.pending.is_some() || self.running.is_some() {
            return Ok(());
        }
        if acc_index >= accounts.get_account_list().len() as u32
            || ver_index >= games.version_count() as u32
        {
            return Err(LauncherError::OutOfRange);
        }

        self.ui
            .send(UIUpdate::SetHomePageStatus(home::State::LoggingIn))?;
        accounts.refresh_for_launch(acc_index).await?;

        self.ui
            .send(UIUpdate::SetHomePageStatus(home::State::Launching))?;
        tokio::task::yield_now().await;

        let account = accounts.get(acc_index).clone();
        let version = games.version(ver_index).clone();
        let game_path = std::path::absolute(&config.general().game_path)?;
        let game_dir = version.game_dir(&game_path);
        let mirrors =
            crate::config::ConfigDL::mirrors_from_downloader(tasks.downloader().get_config());
        let authlib_injector = if account.account_type == mc::account::AccountType::AuthlibInjector
        {
            let use_bmclapi = mirrors.game_source.contains("bmclapi2.bangbang93.com");
            Some(
                crate::account::ensure_authlib_injector(std::path::Path::new("tools"), use_bmclapi)
                    .await?,
            )
        } else {
            None
        };
        let options = LaunchOptions {
            mirrors,
            authlib_injector,
        };
        let (cmd_list, dl_list) =
            get_launch_command_with_options(&account, &version, &game_path, &options).await?;

        // 如果未选择 Java，先检查该版本是否需要特定主版本且本机缺失兼容 Java
        let java_path = match version.java_index {
            Some(idx) => java.get_java_path_by_index(idx)?,
            None => {
                if let Some(min_java) =
                    crate::java::min_java_version_for_mc(version.profile(), &game_path)
                    && java.find_best_java_index(Some(&min_java)).is_none()
                {
                    let major =
                        crate::java_download::target_download_major(min_java.feature().into());
                    self.ui
                        .send(UIUpdate::SetHomePageStatus(home::State::Spare))?;
                    self.ui.send(UIUpdate::SetHomePageProgress(0.0, 0, 0))?;
                    self.ui.send(UIUpdate::PromptDownloadJava(major))?;
                    return Ok(());
                }
                PathBuf::from("java")
            }
        };

        // 有些模组直接使用工作目录而非 --gameDir。切换目录前先解析相对的可执行文件路径，
        // 单独的命令名仍留给 PATH 查找。
        let executable = |path: PathBuf| {
            if path.components().count() > 1 {
                std::path::absolute(path)
            } else {
                Ok(path)
            }
        };
        let java_path = executable(java_path)?;
        let mut command = if version.wrapper.is_empty() {
            Command::new(java_path)
        } else {
            let mut cmd = Command::new(executable(PathBuf::from(&version.wrapper))?);
            cmd.arg(java_path);
            cmd
        };
        if version.separated || version.instance_id.is_some() {
            command.current_dir(&game_dir);
        }
        command.args(cmd_list);
        let close_after_launch = config.general().close_after_launch;

        if !dl_list.is_empty() {
            self.ui
                .send(UIUpdate::SetHomePageStatus(home::State::Downloading))?;
            tokio::task::yield_now().await;

            let tasks_list: Vec<downloader::task::TaskInfo> = dl_list
                .into_iter()
                .map(|i| {
                    let mut task = downloader::task::TaskInfo::new(
                        i.url,
                        i.save_path,
                        i.sha1,
                        i.sha1_url,
                        None,
                        i.on_finish,
                        None,
                        None,
                    );
                    task.expected_size = i.size;
                    task
                })
                .collect();

            let id = version.key();
            tasks.downloader().add_taskset(id.clone(), tasks_list);
            tasks.downloader().start_taskset(id.clone())?;

            // 下载在后台进行，立即返回主事件循环以保持暂停/取消和页面操作响应
            self.pending = Some(PendingLaunch {
                id,
                game_dir,
                command,
                last_progress: 0.0,
                close_after_launch,
            });
            return Ok(());
        }

        self.spawn_game(version.key(), game_dir, command, close_after_launch)
    }

    /// 处理启动前资源下载任务集的广播更新；下载完成后自动拉起游戏进程
    pub fn handle_download_status(
        &mut self,
        info: &TaskSetStatusInfo,
        config: &ConfigManager,
    ) -> Result<(), LauncherError> {
        let Some(pending) = &mut self.pending else {
            return Ok(());
        };
        if pending.id != info.id {
            return Ok(());
        }

        let mode = config.general().progress_mode;
        match info.status_by_number {
            downloader::taskset::TaskSetStatus::Completed(total) => {
                let mut last_progress = pending.last_progress;
                self.send_home_progress(info.progress, (total, total), mode, &mut last_progress)?;
                let pending = self.pending.take().ok_or(LauncherError::Unknown)?;
                self.spawn_game(
                    pending.id,
                    pending.game_dir,
                    pending.command,
                    pending.close_after_launch,
                )
            }
            downloader::taskset::TaskSetStatus::Failed => {
                let pending = self.pending.take().ok_or(LauncherError::Unknown)?;
                error!("Failed to download {}.", pending.id);
                self.ui
                    .send(UIUpdate::SetHomePageStatus(home::State::Spare))?;
                self.ui.send(UIUpdate::SetHomePageProgress(0.0, 0, 0))?;
                Err(LauncherError::DownloadFailed(pending.id))
            }
            downloader::taskset::TaskSetStatus::Cancelled => {
                self.pending = None;
                self.ui
                    .send(UIUpdate::SetHomePageStatus(home::State::Spare))?;
                self.ui.send(UIUpdate::SetHomePageProgress(0.0, 0, 0))?;
                Err(LauncherError::Interrupted)
            }
            downloader::taskset::TaskSetStatus::Downloading(downloaded, total)
            | downloader::taskset::TaskSetStatus::Paused(downloaded, total) => {
                let mut last_progress = pending.last_progress;
                self.send_home_progress(
                    info.progress,
                    (downloaded, total),
                    mode,
                    &mut last_progress,
                )?;
                if let Some(pending) = &mut self.pending {
                    pending.last_progress = last_progress;
                }
                Ok(())
            }
            downloader::taskset::TaskSetStatus::Pending(total) => {
                let mut last_progress = pending.last_progress;
                self.send_home_progress(info.progress, (0, total), mode, &mut last_progress)?;
                if let Some(pending) = &mut self.pending {
                    pending.last_progress = last_progress;
                }
                Ok(())
            }
        }
    }

    /// 停止正在运行的游戏进程
    pub fn stop_game(&mut self) {
        if let Some(mut running) = self.running.take() {
            if let Some(tx) = running.kill_tx.take() {
                let _ = tx.send(());
            }
        }
    }

    /// 处理游戏进程退出事件：恢复主页状态，并在异常退出时展示退出码与末尾日志
    pub fn handle_game_exit(&mut self, event: GameExitEvent) -> Result<(), LauncherError> {
        self.running = None;
        self.ui
            .send(UIUpdate::SetHomePageStatus(home::State::Spare))?;
        self.ui.send(UIUpdate::SetHomePageProgress(0.0, 0, 0))?;

        if !event.killed_by_user && event.code != Some(0) {
            let detail = i_format_exit_detail(&event);
            error!("Minecraft {} exited abnormally:\n{detail}", event.version);
            self.ui
                .send(UIUpdate::ShowMsgBox(MsgID::GameExited, detail))?;
        }
        Ok(())
    }

    fn spawn_game(
        &mut self,
        version: String,
        game_dir: PathBuf,
        mut cmd: Command,
        close_after_launch: bool,
    ) -> Result<(), LauncherError> {
        self.ui
            .send(UIUpdate::SetHomePageStatus(home::State::Launching))?;
        self.ui.send(UIUpdate::SetHomePageProgress(0.5, 1, 2))?;

        if close_after_launch {
            // 启动器即将退出，不接管管道以避免子进程写入时触发 SIGPIPE
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
            cmd.spawn()?;
            self.ui.send(UIUpdate::SetHomePageProgress(1.0, 2, 2))?;
            self.ui.send(UIUpdate::Quit)?;
            return Ok(());
        }

        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (kill_tx, mut kill_rx) = oneshot::channel();
        self.running = Some(RunningGame {
            game_dir,
            kill_tx: Some(kill_tx),
        });
        let _ = self.ui.send(UIUpdate::ClearGameLog(version.clone()));
        self.ui.send(UIUpdate::SetHomePageProgress(1.0, 2, 2))?;
        self.ui
            .send(UIUpdate::SetHomePageStatus(home::State::Running))?;

        let exit_tx = self.exit_tx.clone();
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let tail = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(
                MAX_TAIL_LINES,
            )));
            let (log_tx, mut log_rx) = unbounded_channel::<(String, bool)>();
            let batcher_task = tokio::spawn(async move {
                let mut batch = Vec::with_capacity(32);
                let mut tick = tokio::time::interval(Duration::from_millis(100));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        item = log_rx.recv() => {
                            match item {
                                Some(entry) => {
                                    batch.push(entry);
                                    if batch.len() >= 32 {
                                        let _ = ui.send(UIUpdate::AppendGameLog(std::mem::take(&mut batch)));
                                    }
                                }
                                None => {
                                    if !batch.is_empty() {
                                        let _ = ui.send(UIUpdate::AppendGameLog(batch));
                                    }
                                    break;
                                }
                            }
                        }
                        _ = tick.tick(), if !batch.is_empty() => {
                            let _ = ui.send(UIUpdate::AppendGameLog(std::mem::take(&mut batch)));
                        }
                    }
                }
            });

            let stdout_task = stdout.map(|out| {
                let tail = Arc::clone(&tail);
                let ver = version.clone();
                let log_tx = log_tx.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(out).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        info!("[MC/{ver}] {line}");
                        i_push_log_line(&tail, line.clone());
                        let _ = log_tx.send((line, false));
                    }
                })
            });

            let stderr_task = stderr.map(|err| {
                let tail = Arc::clone(&tail);
                let ver = version.clone();
                let log_tx = log_tx.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(err).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        warn!("[MC/{ver} stderr] {line}");
                        i_push_log_line(&tail, format!("[stderr] {line}"));
                        let _ = log_tx.send((line, true));
                    }
                })
            });
            drop(log_tx);

            let (code, killed_by_user) = tokio::select! {
                status = child.wait() => {
                    let code = match status {
                        Ok(status) => status.code(),
                        Err(e) => {
                            error!("Failed waiting for Minecraft process: {e}");
                            None
                        }
                    };
                    (code, false)
                }
                _ = &mut kill_rx => {
                    info!("Stopping Minecraft {version} on user request.");
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    (None, true)
                }
            };

            // 等待标准输出/错误日志排空，避免丢失崩溃前的最后几行输出
            if let Some(task) = stdout_task {
                let _ = tokio::time::timeout(Duration::from_millis(500), task).await;
            }
            if let Some(task) = stderr_task {
                let _ = tokio::time::timeout(Duration::from_millis(500), task).await;
            }
            let _ = tokio::time::timeout(Duration::from_millis(500), batcher_task).await;

            let tail_logs = i_collect_tail_logs(&tail);
            let _ = exit_tx.send(GameExitEvent {
                version,
                code,
                tail_logs,
                killed_by_user,
            });
        });

        Ok(())
    }

    /// 根据配置的进度显示方式，向主页发送进度更新。
    /// `size_progress` 为按字节计算的 (downloaded, total)，
    /// `number_progress` 为按任务数量计算的 (completed, total)。
    /// 按大小时钳制为单调递增，避免任务开始后分母变化导致进度倒退。
    fn send_home_progress(
        &self,
        size_progress: (u64, u64),
        number_progress: (u64, u64),
        mode: frontend::ProgressMode,
        last_progress: &mut f32,
    ) -> Result<(), LauncherError> {
        let (size_downloaded, size_total) = size_progress;
        let (number_done, number_total) = number_progress;
        let size_progress = if size_total != 0 {
            size_downloaded as f32 / size_total as f32
        } else {
            0.0
        };
        let number_progress = if number_total != 0 {
            number_done as f32 / number_total as f32
        } else {
            0.0
        };

        match mode {
            frontend::ProgressMode::BySize => {
                let progress = size_progress.max(*last_progress).min(1.0);
                *last_progress = progress;
                self.ui.send(UIUpdate::SetHomePageProgress(
                    progress,
                    size_downloaded as u32,
                    size_total as u32,
                ))
            }
            frontend::ProgressMode::ByNumber => self.ui.send(UIUpdate::SetHomePageProgress(
                number_progress,
                number_done as u32,
                number_total as u32,
            )),
            frontend::ProgressMode::Both => {
                let progress = size_progress.max(*last_progress).min(1.0);
                *last_progress = progress;
                self.ui.send(UIUpdate::SetHomePageProgress(
                    progress,
                    number_done as u32,
                    number_total as u32,
                ))
            }
        }
    }
}

fn i_push_log_line(tail: &Arc<Mutex<VecDeque<String>>>, line: String) {
    if let Ok(mut guard) = tail.lock() {
        if guard.len() >= MAX_TAIL_LINES {
            guard.pop_front();
        }
        guard.push_back(line);
    }
}

fn i_collect_tail_logs(tail: &Arc<Mutex<VecDeque<String>>>) -> String {
    let Ok(guard) = tail.lock() else {
        return String::new();
    };
    let joined = guard.iter().cloned().collect::<Vec<_>>().join("\n");
    if joined.chars().count() <= MAX_TAIL_CHARS {
        return joined;
    }
    let skip = joined.chars().count().saturating_sub(MAX_TAIL_CHARS);
    joined.chars().skip(skip).collect()
}

fn i_format_exit_detail(event: &GameExitEvent) -> String {
    let code_str = match event.code {
        Some(code) => code.to_string(),
        None => "terminated by signal".to_string(),
    };
    if event.tail_logs.is_empty() {
        format!("Version: {}\nExit code: {code_str}", event.version)
    } else {
        format!(
            "Version: {}\nExit code: {code_str}\n\n{}",
            event.version, event.tail_logs
        )
    }
}
