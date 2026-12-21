//! CEMCL Application Runtime
//!
//! `AppRuntime` 只负责组合各 manager 并分发 UI 命令；
//! 账号、Java、游戏、下载与启动的具体逻辑分别位于对应的 manager。

use frontend::{
    UICommand, UIUpdate,
    forms::{FormCommand, FormUpdate},
};
use log::error;
use mc::MCInstallation;

use crate::{
    LauncherError,
    account::AccountManager,
    config::{ConfigDL, ConfigManager},
    game::GameManager,
    java::JavaManager,
    launch::LaunchManager,
    resources::{ResourceManager, instance_info},
    tasks::TaskManager,
    ui::UiSender,
};

pub struct AppRuntime {
    account_manager: AccountManager,
    cmd_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<UICommand>>,
    config: ConfigManager,
    games: GameManager,
    java_manager: JavaManager,
    launch: LaunchManager,
    resources: ResourceManager,
    tasks: TaskManager,
    ui: UiSender,
}

impl AppRuntime {
    pub fn new(
        update_sender: tokio::sync::mpsc::UnboundedSender<UIUpdate>,
        cmd_receiver: tokio::sync::mpsc::UnboundedReceiver<UICommand>,
    ) -> Result<Self, LauncherError> {
        let ui = UiSender::new(update_sender);
        let (config, config_dl, config_mc) = ConfigManager::load()?;
        let tasks = TaskManager::new(config_dl.into(), ui.clone());
        let account_manager = AccountManager::new(ui.clone())?;
        let mut java_manager = JavaManager::new(ui.clone())?;
        let mut games = GameManager::new(config_mc, ui.clone())?;
        // java.json 中的失效项已删除、系统 Java 已合并并按版本排序；
        // 先按路径修正版本中记录的 java_index，再为未选择 Java 的版本自动匹配
        games.remap_java_indices(&java_manager.take_index_map())?;
        games.resolve_java_indices(&java_manager);
        let resources = ResourceManager::new(ui.clone())?;

        Ok(Self {
            account_manager,
            cmd_receiver: Some(cmd_receiver),
            config,
            games,
            java_manager,
            launch: LaunchManager::new(ui.clone()),
            resources,
            tasks,
            ui,
        })
    }

    fn init(&mut self) -> Result<(), LauncherError> {
        self.account_manager.init()?;
        self.refresh_ui_info()?;
        self.refresh_ui_config()?;
        self.java_manager.refresh_ui_list()?;
        self.games.refresh_ui_version_list()
    }

    /// 分发 UI 命令；具体业务由各 manager 处理
    async fn handle(&mut self, cmd: UICommand) -> Result<(), LauncherError> {
        match cmd {
            UICommand::Form(id, command) => match self.handle_form(command).await {
                Ok(result) => self.ui.send(UIUpdate::Form(id, result)),
                Err(e) => {
                    self.ui.send(UIUpdate::Form(id, FormUpdate::Failed))?;
                    Err(e)
                }
            },
            UICommand::CancelLogin => {
                self.account_manager.cancel_login();
                Ok(())
            }
            UICommand::ClearGameCache => {
                self.games.clear_cache();
                Ok(())
            }
            UICommand::DelAccount(index) => self.account_manager.del_from_ui(index),
            UICommand::DelJava(index) => {
                self.java_manager.del_from_ui(index)?;
                let index_map = self.java_manager.take_index_map();
                self.games.remap_java_indices(&index_map)
            }
            UICommand::EditAccount(index, account) => {
                self.account_manager.edit_from_ui(index, *account)
            }
            UICommand::HideForgeDownloadDialog => self.games.hide_forge_download_dialog(),
            UICommand::CancelForgeDownload => self.games.cancel_forge_download(&self.tasks),
            UICommand::PauseTaskSet(id) => {
                self.tasks.pause(id);
                Ok(())
            }
            UICommand::ResumeTaskSet(id) => {
                self.tasks.resume(id);
                Ok(())
            }
            UICommand::CancelTaskSet(id) => {
                self.tasks.cancel(id);
                Ok(())
            }
            UICommand::SearchResources(source, kind, query, index) => {
                let filter = if index < 0 {
                    None
                } else {
                    Some(instance_info(
                        &self.resource_instance(index)?,
                        &self.config.general().game_path,
                    ))
                };
                self.resources
                    .search(source, kind, &query, filter.as_ref())
                    .await
            }
            UICommand::GetResourceVersions(source, kind, project, preferred, automatic) => {
                if !automatic && (preferred < 0 || preferred as usize >= self.games.version_count())
                {
                    return Err(LauncherError::OutOfRange);
                }
                let mut candidates: Vec<_> = (0..self.games.version_count() as i32)
                    .filter(|&i| automatic || i == preferred)
                    .map(|i| {
                        (
                            i,
                            instance_info(
                                self.games.version(i as u32),
                                &self.config.general().game_path,
                            ),
                        )
                    })
                    .collect();
                candidates
                    .sort_by_key(|(index, info)| (info.mc_version.is_none(), *index != preferred));
                self.resources
                    .select(source, kind, &project, &candidates)
                    .await
            }
            UICommand::OpenResourcePage(url) => {
                webbrowser::open(&url)?;
                Ok(())
            }
            UICommand::DownloadResource(source, kind, project, version, instance) => {
                let installation = self.resource_instance(instance)?;
                self.resources.download(
                    source,
                    kind,
                    &project,
                    &version,
                    &installation,
                    &self.config.general().game_path,
                    &self.tasks,
                )
            }
            UICommand::SetConfig(config) => self.config.apply(
                *config,
                self.tasks.downloader_mut(),
                self.games.version_manager_mut(),
            ),
            UICommand::SetDefaultJava(index) => self.java_manager.set_default_from_ui(index),
            UICommand::Start(acc_index, ver_index) => {
                self.launch
                    .start(
                        acc_index,
                        ver_index,
                        &mut self.account_manager,
                        &mut self.games,
                        &self.java_manager,
                        &self.config,
                        &mut self.tasks,
                    )
                    .await
            }
            UICommand::StopGame => {
                self.launch.stop_game();
                Ok(())
            }
            UICommand::SwitchAccount(index) => self.account_manager.switch_current(index),
            UICommand::SwitchGame(index) => self.games.switch_current(index),
        }
    }

    async fn handle_form(&mut self, command: FormCommand) -> Result<FormUpdate, LauncherError> {
        let game_path = &self.config.general().game_path;
        match command {
            FormCommand::GetOfflineAccount => {
                let account = mc::account::Account::default();
                return Ok(FormUpdate::OfflineAccount(account.user_name, account.uuid));
            }
            FormCommand::AddOfflineAccount(name, uuid) => {
                self.account_manager.add_offline(name, uuid)?
            }
            FormCommand::RequestLogin => {
                let (code, uri) = self.account_manager.request_login().await?;
                return Ok(FormUpdate::LoginReady(code, uri));
            }
            FormCommand::FinishLogin => {
                let (code, uri) = self.account_manager.finish_login()?;
                return Ok(FormUpdate::LoginReady(code, uri));
            }
            FormCommand::CheckJava(path) => {
                let (result, version) = self.java_manager.check((&path).into());
                return Ok(FormUpdate::JavaCheck(path, result, version));
            }
            FormCommand::AddJava(path) => {
                self.java_manager.add_from_ui(path.into())?;
                self.games
                    .remap_java_indices(&self.java_manager.take_index_map())?;
            }
            FormCommand::GetVersions(filter) => {
                return self.games.add_game_list(filter, game_path).await;
            }
            FormCommand::GetLoaders(version, kind) => {
                return self.games.add_mod_list(version, kind).await;
            }
            FormCommand::GetSettings(version, editing) => {
                return self
                    .games
                    .game_settings(&version, editing, game_path, &self.java_manager);
            }
            FormCommand::AddGame(version, kind, index, config) => {
                self.games
                    .add_game(
                        &version,
                        kind,
                        index,
                        *config,
                        game_path,
                        &self.java_manager,
                        &self.tasks,
                    )
                    .await?;
            }
            FormCommand::EditGame(version, config) => self.games.edit_game(&version, *config)?,
            FormCommand::DelGame(version) => self.games.del_game(&version)?,
        }
        Ok(FormUpdate::Saved)
    }

    fn resource_instance(&self, index: i32) -> Result<MCInstallation, LauncherError> {
        if index < 0 || index as usize >= self.games.version_count() {
            return Err(LauncherError::OutOfRange);
        }
        Ok(self.games.version(index as u32).clone())
    }

    fn refresh_ui_info(&self) -> Result<(), LauncherError> {
        self.ui
            .send(UIUpdate::SetAuthors(env!("CARGO_PKG_AUTHORS").into()))?;
        self.ui
            .send(UIUpdate::SetVersion(env!("CARGO_PKG_VERSION").into()))
    }

    fn refresh_ui_config(&self) -> Result<(), LauncherError> {
        let config_dl: ConfigDL = self.tasks.downloader().get_config().clone().into();
        let config_mc = self.games.get_config();
        self.ui
            .send(UIUpdate::SetConfig(Box::new(frontend::Config {
                dl: config_dl.into(),
                general: self.config.general().clone().into(),
                mc: config_mc.clone().into(),
            })))?;

        let java_list = self
            .java_manager
            .info_list(&self.config.general().game_path, None);
        self.ui.send(UIUpdate::SetJavaModel(java_list))?;
        self.ui.send(UIUpdate::SetJavaIndex(
            self.java_manager
                .get_default()
                .map(|i| i as i32)
                .unwrap_or(-1),
        ))
    }

    pub async fn run(&mut self) -> Result<(), LauncherError> {
        self.init()?;
        let mut cmd_receiver = self
            .cmd_receiver
            .take()
            .ok_or(LauncherError::ChannelNotFound)?;
        let mut avatar_receiver = self
            .account_manager
            .take_avatar_receiver()
            .ok_or(LauncherError::ChannelNotFound)?;
        let mut login_receiver = self
            .account_manager
            .take_login_receiver()
            .ok_or(LauncherError::ChannelNotFound)?;
        let mut game_exit_receiver = self
            .launch
            .take_exit_receiver()
            .ok_or(LauncherError::ChannelNotFound)?;
        loop {
            tokio::select! {
                Some(cmd) = cmd_receiver.recv() => {
                    if let Err(e) = self.handle(cmd).await {
                        error!("{e}");
                        let (msgid, detail) = e.ui_msg();
                        self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                        self.ui.send(UIUpdate::SetHomePageStatus(frontend::home::State::Spare))?;
                        self.ui.send(UIUpdate::SetHomePageProgress(0.0, 0, 0))?;
                        self.ui.send(UIUpdate::SetResourceIdle)?;
                    }
                },
                Some((uuid, avatar)) = avatar_receiver.recv() => {
                    self.account_manager.handle_avatar_update(uuid, avatar)?;
                },
                Some(result) = login_receiver.recv() => {
                    if let Err(e) = self.account_manager.handle_login_result(result) {
                        error!("{e}");
                        let (msgid, detail) = e.ui_msg();
                        self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                    }
                },
                Some(exit) = game_exit_receiver.recv() => {
                    self.launch.handle_game_exit(exit)?;
                },
                info = self.tasks.recv() => {
                    let info = info?;
                    self.tasks.handle_broadcast(info.clone())?;
                    self.games.handle_download_status(&info)?;
                    if let Err(e) = self.launch.handle_download_status(&info, &self.config) {
                        error!("{e}");
                        let (msgid, detail) = e.ui_msg();
                        self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                    }
                },
            }
        }
    }
}
