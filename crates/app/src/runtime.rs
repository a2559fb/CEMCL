//! CEMCL Application Runtime
//!
//! `AppRuntime` 只负责组合各 manager 并分发 UI 命令；
//! 账号、Java、游戏、下载与启动的具体逻辑分别位于对应的 manager。

use frontend::{
    BrowseTarget, UICommand, UIUpdate, UpdateStatus,
    forms::{FormCommand, FormUpdate},
    game::InstanceAction,
};
use log::error;
use mc::MCInstallation;
use std::{collections::HashMap, path::PathBuf};

use crate::{
    LauncherError,
    account::AccountManager,
    config::{ConfigDL, ConfigManager},
    game::GameManager,
    java::JavaManager,
    launch::LaunchManager,
    modpack::ModpackManifest,
    resources::{ResourceManager, instance_info},
    tasks::TaskManager,
    ui::UiSender,
};

struct PendingModpackInstall {
    taskset_id: String,
    archive_path: PathBuf,
    manifest: ModpackManifest,
}

pub struct AppRuntime {
    account_manager: AccountManager,
    cmd_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<UICommand>>,
    config: ConfigManager,
    games: GameManager,
    java_manager: JavaManager,
    launch: LaunchManager,
    // Keep task broadcasts, cancellation and process exit notifications responsive during resolution.
    mod_job: tokio::task::JoinSet<Result<(), LauncherError>>,
    browse_job: tokio::task::JoinSet<(BrowseTarget, Option<PathBuf>)>,
    update_job: tokio::task::JoinSet<UpdateStatus>,
    java_download_job: tokio::task::JoinSet<Result<PathBuf, LauncherError>>,
    updating: Option<String>,
    pending_log_export: Option<String>,
    pending_modpack_downloads: HashMap<String, PathBuf>,
    pending_modpack_install: Option<PendingModpackInstall>,
    resources: ResourceManager,
    tasks: TaskManager,
    ui: UiSender,
}

impl AppRuntime {
    pub fn new(
        update_sender: tokio::sync::mpsc::UnboundedSender<UIUpdate>,
        cmd_receiver: tokio::sync::mpsc::UnboundedReceiver<UICommand>,
        path_java: Option<PathBuf>,
    ) -> Result<Self, LauncherError> {
        let ui = UiSender::new(update_sender);
        let (config, config_dl, config_mc) = ConfigManager::load()?;
        if !config.proxy().is_empty() {
            if let Err(e) = utils::set_http_proxy(Some(config.proxy())) {
                log::warn!(
                    "Ignoring invalid saved proxy configuration ({e}); using direct connection"
                );
            }
        }
        let tasks = TaskManager::new(config_dl.into(), ui.clone());
        let account_manager = AccountManager::new(ui.clone())?;
        let mut java_manager = JavaManager::new(ui.clone(), path_java)?;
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
            mod_job: tokio::task::JoinSet::new(),
            browse_job: tokio::task::JoinSet::new(),
            update_job: tokio::task::JoinSet::new(),
            java_download_job: tokio::task::JoinSet::new(),
            updating: None,
            pending_log_export: None,
            pending_modpack_downloads: HashMap::new(),
            pending_modpack_install: None,
            resources,
            tasks,
            ui,
        })
    }

    fn init(&mut self) -> Result<(), LauncherError> {
        self.account_manager.init()?;
        self.refresh_ui_info()?;
        self.refresh_ui_config()?;
        if let Some(total_mb) = crate::memory::detect_system_memory_mb() {
            let (rec_xms, rec_xmx) = crate::memory::recommended_memory(total_mb);
            self.ui.send(UIUpdate::SetMemoryInfo {
                total_mb: total_mb.min(u32::MAX as u64) as u32,
                rec_xms,
                rec_xmx,
            })?;
        }
        self.spawn_update_check(true);
        self.java_manager.refresh_ui_list()?;
        self.games.refresh_ui_version_list()
    }

    fn spawn_update_check(&mut self, silent: bool) {
        self.update_job.spawn(async move {
            match crate::updater::check_for_updates(
                env!("CARGO_PKG_VERSION"),
                crate::updater::DEFAULT_RELEASE_API,
            )
            .await
            {
                Ok(Some(info)) => UpdateStatus::Available {
                    version: info.latest_version,
                    url: info.release_url,
                },
                Ok(None) => {
                    if silent {
                        UpdateStatus::Idle
                    } else {
                        UpdateStatus::UpToDate
                    }
                }
                Err(e) => {
                    log::warn!("Update check failed: {e}");
                    if silent {
                        UpdateStatus::Idle
                    } else {
                        UpdateStatus::Failed
                    }
                }
            }
        });
    }

    fn check_idle(&self, dir: &std::path::Path) -> Result<(), LauncherError> {
        if self.launch.uses_dir(&std::path::absolute(dir)?)
            || self.tasks.downloader().writes_under(&dir.join("mods"))
            || self
                .tasks
                .downloader()
                .writes_under(&dir.join("shaderpacks"))
            || self
                .tasks
                .downloader()
                .writes_under(&dir.join("resourcepacks"))
            || self
                .updating
                .as_deref()
                .is_some_and(|id| self.games.instance(id).is_ok_and(|i| i.game_dir == dir))
        {
            return Err(LauncherError::FileBusy);
        }
        Ok(())
    }

    fn instance_command(&mut self, id: &str, action: InstanceAction) -> Result<(), LauncherError> {
        if !matches!(
            action,
            InstanceAction::Refresh(_) | InstanceAction::OpenFolder(_)
        ) {
            self.check_idle(&self.games.instance(id)?.game_dir)?;
        }
        let update = matches!(action, InstanceAction::Update(_));
        match action {
            InstanceAction::Update(file) | InstanceAction::Dependencies(file) => {
                if self.updating.is_some() {
                    return Err(LauncherError::FileBusy);
                }
                let instance = self.games.instance(id)?;
                if !crate::mods::list(&instance.game_dir)?
                    .iter()
                    .any(|(name, _)| name == &file)
                {
                    return Err(LauncherError::FileNotFound);
                }
                self.updating = Some(id.to_owned());
                self.mod_job.spawn(async move {
                    crate::mod_updates::resolve(&instance, &file, update).await
                });
                Ok(())
            }
            _ => self.games.manage_instance(id, action),
        }
    }

    fn instance_failed(&self, id: String, err: LauncherError) -> Result<(), LauncherError> {
        error!("{err}");
        self.ui.send(UIUpdate::InstanceFailed(id))?;
        let (msg, detail) = err.ui_msg();
        self.ui.send(UIUpdate::ShowMsgBox(msg, detail))
    }

    /// 分发 UI 命令；具体业务由各 manager 处理
    async fn handle(&mut self, cmd: UICommand) -> Result<(), LauncherError> {
        match cmd {
            UICommand::Instance(id, action) => match self.instance_command(&id, action) {
                Ok(()) => Ok(()),
                Err(err) => self.instance_failed(id, err),
            },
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
            UICommand::CancelForgeDownload => {
                self.pending_modpack_install = None;
                self.games.cancel_forge_download(&self.tasks)
            }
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
                if !automatic
                    && (preferred < 0 || preferred as usize >= self.games.active_versions().count())
                {
                    return Err(LauncherError::OutOfRange);
                }
                let mut candidates: Vec<_> = self
                    .games
                    .active_versions()
                    .enumerate()
                    .filter(|(i, _)| automatic || *i as i32 == preferred)
                    .map(|(i, game)| {
                        (
                            i as i32,
                            instance_info(game, &self.config.general().game_path),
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
            UICommand::Browse(target) => {
                let initial_dir = match &target {
                    BrowseTarget::GamePath => {
                        let p = &self.config.general().game_path;
                        if p.is_dir() { Some(p.clone()) } else { None }
                    }
                    _ => None,
                };
                self.browse_job.spawn(async move {
                    let chosen = crate::dialogs::pick_path(&target, initial_dir).await;
                    (target, chosen)
                });
                Ok(())
            }
            UICommand::CheckUpdate => {
                self.ui
                    .send(UIUpdate::SetUpdateStatus(UpdateStatus::Checking))?;
                self.spawn_update_check(false);
                Ok(())
            }
            UICommand::DownloadJava(provider, major) => {
                if !self.java_download_job.is_empty() {
                    return Err(LauncherError::FileBusy);
                }
                self.ui
                    .send(UIUpdate::JavaDownloadProgress(true, 0.0, String::new()))?;
                let ui = self.ui.clone();
                self.java_download_job.spawn(async move {
                    let asset = crate::java_download::fetch_java_asset(provider, major).await?;
                    let progress_ui = ui.clone();
                    crate::java_download::download_and_install_java(
                        &asset,
                        std::path::Path::new("runtimes"),
                        move |p| {
                            let _ = progress_ui.send(UIUpdate::JavaDownloadProgress(
                                true,
                                p,
                                String::new(),
                            ));
                        },
                    )
                    .await
                });
                Ok(())
            }
            UICommand::ExportGameLogs(content) => {
                self.pending_log_export = Some(content);
                self.browse_job.spawn(async move {
                    let chosen =
                        crate::dialogs::pick_path(&BrowseTarget::ExportGameLog, None).await;
                    (BrowseTarget::ExportGameLog, chosen)
                });
                Ok(())
            }
            UICommand::DownloadResource(source, kind, project, version, instance) => {
                if kind == frontend::resources::ResourceKind::Modpack {
                    let (taskset_id, save_path) = self
                        .resources
                        .download(
                            source,
                            kind,
                            &project,
                            &version,
                            None,
                            &self.config.general().game_path,
                            &self.tasks,
                        )
                        .await?;
                    self.pending_modpack_downloads.insert(taskset_id, save_path);
                    return Ok(());
                }
                let installation = self.games.version(self.games.i_version_index(&instance)?);
                if kind == frontend::resources::ResourceKind::Mod {
                    let dir = installation.game_dir(&self.config.general().game_path);
                    if self.launch.uses_dir(&std::path::absolute(&dir)?) || self.updating.is_some()
                    {
                        return Err(LauncherError::FileBusy);
                    }
                }
                self.resources
                    .download(
                        source,
                        kind,
                        &project,
                        &version,
                        Some(installation),
                        &self.config.general().game_path,
                        &self.tasks,
                    )
                    .await?;
                Ok(())
            }
            UICommand::SetConfig(config) => {
                let old_proxy = self.config.proxy().to_owned();
                let old_path = self.config.general().game_path.clone();
                self.config.apply(
                    *config,
                    self.tasks.downloader_mut(),
                    self.games.version_manager_mut(),
                )?;
                let new_proxy = self.config.proxy();
                if new_proxy != old_proxy {
                    let arg = (!new_proxy.is_empty()).then_some(new_proxy);
                    let client = utils::set_http_proxy(arg)?;
                    self.tasks.downloader_mut().set_client(client);
                }
                if self.config.general().game_path != old_path {
                    self.games.reload_for_config(&self.java_manager)?;
                }
                Ok(())
            }
            UICommand::SetDefaultJava(index) => self.java_manager.set_default_from_ui(index),
            UICommand::Start(acc_index, id) => {
                let ver_index = self.games.i_version_index(&id)?;
                let installation = self.games.version(ver_index);
                if self.games.upgrading(&installation.version) {
                    return Err(LauncherError::FileBusy);
                }
                self.check_idle(&installation.game_dir(&self.config.general().game_path))?;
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
            UICommand::SwitchGame(id) => {
                self.games.switch_current(self.games.i_version_index(&id)?)
            }
        }
    }

    async fn handle_form(&mut self, command: FormCommand) -> Result<FormUpdate, LauncherError> {
        let game_path = &self.config.general().game_path;
        let mirrors = ConfigDL::mirrors_from_downloader(self.tasks.downloader().get_config());
        match command {
            FormCommand::GetOfflineAccount => {
                let account = mc::account::Account::default();
                return Ok(FormUpdate::OfflineAccount(account.user_name, account.uuid));
            }
            FormCommand::AddOfflineAccount(name, uuid) => {
                self.account_manager.add_offline(name, uuid)?
            }
            FormCommand::AddYggdrasilAccount(server, user, pass) => {
                if let Some(profiles) = self
                    .account_manager
                    .login_yggdrasil(server, user, pass)
                    .await?
                {
                    return Ok(FormUpdate::YggdrasilProfiles(profiles));
                }
            }
            FormCommand::SelectYggdrasilProfile(index) => {
                self.account_manager
                    .select_yggdrasil_profile(index as usize)?;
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
            FormCommand::CreateInstance(group, pattern) => {
                self.games.create_instance(&group, &pattern)?
            }
            FormCommand::DuplicateInstance(source, pattern) => {
                self.check_idle(&self.games.instance(&source)?.game_dir)?;
                self.games.duplicate_instance(&source, &pattern)?
            }
            FormCommand::ListUpgrades(group) => {
                return self.games.list_upgrades(&group, &mirrors).await;
            }
            FormCommand::InstallUpgrade(group, index) => {
                self.check_group(&group)?;
                self.games
                    .install_upgrade(
                        &group,
                        index,
                        game_path,
                        &self.java_manager,
                        &self.tasks,
                        &mirrors,
                    )
                    .await?;
            }
            FormCommand::GetVersions(filter) => {
                return self.games.add_game_list(filter, game_path, &mirrors).await;
            }
            FormCommand::GetLoaders(version, kind) => {
                return self.games.add_mod_list(version, kind, &mirrors).await;
            }
            FormCommand::GetSettings(version, editing) => {
                return self
                    .games
                    .game_settings(&version, editing, game_path, &self.java_manager);
            }
            FormCommand::AddGame(version, kind, index, config) => {
                if crate::memory::validate_memory_pair(&config.xms, &config.xmx, true).is_err() {
                    return Err(LauncherError::GameConfigError);
                }
                self.games
                    .add_game(
                        &version,
                        kind,
                        index,
                        *config,
                        game_path,
                        &self.java_manager,
                        &self.tasks,
                        &mirrors,
                    )
                    .await?;
            }
            FormCommand::EditGame(version, name, config) => {
                if crate::memory::validate_memory_pair(&config.xms, &config.xmx, true).is_err() {
                    return Err(LauncherError::GameConfigError);
                }
                self.check_group(&version)?;
                if self
                    .games
                    .version(self.games.i_version_index(&version)?)
                    .instance_id
                    .as_ref()
                    .is_some_and(|old| old != &name)
                    && self
                        .tasks
                        .downloader()
                        .writes_under(&self.games.instance(&version)?.game_dir)
                {
                    return Err(LauncherError::FileBusy);
                }
                self.games.edit_game(&version, name, *config)?;
            }
            FormCommand::DelGame(version) => {
                self.check_group(&version)?;
                if self
                    .tasks
                    .downloader()
                    .writes_under(&self.games.instance(&version)?.game_dir)
                {
                    return Err(LauncherError::FileBusy);
                }
                self.games.del_game(&version)?;
            }
            FormCommand::DelVersion(group) => {
                self.check_group(&group)?;
                // Include paused instances and non-mod downloads in the deletion guard.
                for dir in [
                    game_path.join("versions").join(&group),
                    game_path.join("instances").join(&group),
                ] {
                    if self.tasks.downloader().writes_under(&dir) {
                        return Err(LauncherError::FileBusy);
                    }
                }
                self.games.del_version(&group)?;
            }
        }
        Ok(FormUpdate::Saved)
    }

    fn check_group(&self, id: &str) -> Result<(), LauncherError> {
        let game = self.games.version(self.games.i_version_index(id)?);
        if self.games.upgrading(&game.version) {
            return Err(LauncherError::FileBusy);
        }
        for v in self
            .games
            .active_versions()
            .filter(|v| v.version == id || v.key() == id)
        {
            self.check_idle(&v.game_dir(&self.config.general().game_path))?;
        }
        Ok(())
    }

    fn resource_instance(&self, index: i32) -> Result<MCInstallation, LauncherError> {
        let index = usize::try_from(index).map_err(|_| LauncherError::OutOfRange)?;
        self.games
            .active_versions()
            .nth(index)
            .cloned()
            .ok_or(LauncherError::OutOfRange)
    }

    fn refresh_ui_info(&self) -> Result<(), LauncherError> {
        self.ui
            .send(UIUpdate::SetAuthors(env!("CARGO_PKG_AUTHORS").into()))?;
        self.ui
            .send(UIUpdate::SetVersion(env!("CARGO_PKG_VERSION").into()))
    }

    fn refresh_ui_config(&self) -> Result<(), LauncherError> {
        let mut config_dl: ConfigDL = self.tasks.downloader().get_config().clone().into();
        config_dl.proxy = self.config.proxy().to_owned();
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

    async fn handle_browse_result(
        &mut self,
        target: BrowseTarget,
        path: PathBuf,
    ) -> Result<(), LauncherError> {
        match target {
            BrowseTarget::GamePath | BrowseTarget::JavaHome => self.ui.send(
                UIUpdate::BrowseResult(target, path.to_string_lossy().into_owned()),
            ),
            BrowseTarget::ExportGameLog => {
                if let Some(content) = self.pending_log_export.take() {
                    std::fs::write(&path, content)?;
                }
                Ok(())
            }
            BrowseTarget::InstanceIcon(id) => {
                let imported = crate::version::import_instance_icon(
                    &path,
                    std::path::Path::new("instance_icons"),
                )?;
                self.ui.send(UIUpdate::BrowseResult(
                    BrowseTarget::InstanceIcon(id),
                    imported,
                ))
            }
            BrowseTarget::ImportModpack => self.start_modpack_install(path).await,
        }
    }

    async fn start_modpack_install(&mut self, archive_path: PathBuf) -> Result<(), LauncherError> {
        use crate::modpack::{ModpackLoader, parse_modpack};

        let parse_path = archive_path.clone();
        let manifest = tokio::task::spawn_blocking(move || parse_modpack(&parse_path))
            .await
            .map_err(|e| LauncherError::Mod(e.to_string()))??;

        let game_path = self.config.general().game_path.clone();
        let mirrors = ConfigDL::mirrors_from_downloader(self.tasks.downloader().get_config());
        let mc_json = game_path
            .join("versions")
            .join(&manifest.mc_version)
            .join(format!("{}.json", manifest.mc_version));
        let game_type = if !mc_json.is_file() {
            let list = mc::manifest::list_game_with_mirrors(&game_path, &mirrors).await?;
            let mc_dl = list
                .into_iter()
                .find(|v| v.version == manifest.mc_version)
                .ok_or_else(|| {
                    LauncherError::Mod(format!(
                        "Minecraft version {} not found in manifest",
                        manifest.mc_version
                    ))
                })?;
            let game_type = mc_dl.game_type.clone();
            mc::manifest::download_mc_with_mirrors(&game_path, mc_dl, &mirrors).await?;
            game_type
        } else {
            mc::MCType::Release
        };

        match &manifest.loader {
            ModpackLoader::Vanilla => {
                self.games.ensure_version_registered(
                    &manifest.mc_version,
                    game_type,
                    &self.java_manager,
                )?;
                let group = manifest.mc_version.clone();
                self.finish_modpack_install(group, archive_path, manifest)
                    .await
            }
            ModpackLoader::Fabric(ver) => {
                let group = format!("fabric-loader-{ver}-{}", manifest.mc_version);
                mc::manifest::download_fabric_with_mirrors(
                    &game_path,
                    &manifest.mc_version,
                    mc::manifest::Fabric {
                        loader_version: ver.clone(),
                        intermediary_version: String::new(),
                    },
                    &mirrors,
                )
                .await?;
                self.games
                    .ensure_version_registered(&group, game_type, &self.java_manager)?;
                self.finish_modpack_install(group, archive_path, manifest)
                    .await
            }
            ModpackLoader::Quilt(ver) => {
                let group = mc::manifest::download_quilt_with_mirrors(
                    &game_path,
                    &manifest.mc_version,
                    ver,
                    &mirrors,
                )
                .await?;
                self.games
                    .ensure_version_registered(&group, game_type, &self.java_manager)?;
                self.finish_modpack_install(group, archive_path, manifest)
                    .await
            }
            ModpackLoader::Forge(_) | ModpackLoader::NeoForge(_) => {
                match self.games.start_modpack_installer(
                    &manifest.mc_version,
                    &manifest.loader,
                    game_type,
                    &game_path,
                    &self.java_manager,
                    &self.tasks,
                )? {
                    crate::game::ModpackLoaderInstall::Ready(group) => {
                        self.finish_modpack_install(group, archive_path, manifest)
                            .await
                    }
                    crate::game::ModpackLoaderInstall::Pending(taskset_id) => {
                        self.pending_modpack_install = Some(PendingModpackInstall {
                            taskset_id,
                            archive_path,
                            manifest,
                        });
                        Ok(())
                    }
                }
            }
        }
    }

    async fn finish_modpack_install(
        &mut self,
        group: String,
        archive_path: PathBuf,
        manifest: ModpackManifest,
    ) -> Result<(), LauncherError> {
        let desc = if !manifest.summary.is_empty() {
            manifest.summary.clone()
        } else {
            manifest.version.clone()
        };
        let (key, dest_dir) = self
            .games
            .create_modpack_instance(&group, &manifest.name, &desc)?;
        let overrides_dir = manifest.overrides_dir.clone();
        let dest = dest_dir.clone();
        tokio::task::spawn_blocking(move || {
            crate::modpack::extract_overrides(&archive_path, &overrides_dir, &dest)
        })
        .await
        .map_err(|e| LauncherError::Mod(e.to_string()))??;

        let mut all_downloads = manifest.downloads;
        if !manifest.cf_files.is_empty() {
            let cf = crate::modpack::resolve_curseforge_files(
                crate::resources::MCIM_API,
                &manifest.cf_files,
            )
            .await?;
            all_downloads.extend(cf);
        }
        let task_list = crate::modpack::build_modpack_tasks(&dest_dir, &all_downloads)?;
        if !task_list.is_empty() {
            let taskset_id = format!("modpack-{key}");
            self.tasks
                .downloader()
                .add_taskset(taskset_id.clone(), task_list);
            self.tasks.downloader().start_taskset(taskset_id)?;
        }
        Ok(())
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
                Some(result) = self.mod_job.join_next(), if self.updating.is_some() => {
                    let id = self.updating.take().ok_or(LauncherError::Unknown)?;
                    let result = result.map_err(|e| LauncherError::Mod(e.to_string()))
                        .and_then(|r| r)
                        .and_then(|_| self.games.manage_instance(&id, InstanceAction::Refresh(frontend::game::ContentKind::Mods)));
                    if let Err(err) = result { self.instance_failed(id, err)?; }
                },
                Some(result) = self.browse_job.join_next(), if !self.browse_job.is_empty() => {
                    if let Ok((target, Some(path))) = result {
                        if let Err(e) = self.handle_browse_result(target, path).await {
                            error!("{e}");
                            let (msgid, detail) = e.ui_msg();
                            self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                        }
                    }
                },
                Some(result) = self.update_job.join_next(), if !self.update_job.is_empty() => {
                    if let Ok(status) = result {
                        self.ui.send(UIUpdate::SetUpdateStatus(status))?;
                    }
                },
                Some(result) = self.java_download_job.join_next(), if !self.java_download_job.is_empty() => {
                    let res = result
                        .map_err(|e| LauncherError::DownloadFailed(e.to_string()))
                        .and_then(|r| r);
                    match res {
                        Ok(java_home) => {
                            let finish = (|| -> Result<(), LauncherError> {
                                self.java_manager.add_from_ui(java_home)?;
                                self.games
                                    .remap_java_indices(&self.java_manager.take_index_map())?;
                                self.games.resolve_java_indices(&self.java_manager);
                                self.games.refresh_ui_version_list()?;
                                self.ui.send(UIUpdate::JavaDownloadProgress(
                                    false,
                                    1.0,
                                    String::new(),
                                ))
                            })();
                            if let Err(e) = finish {
                                error!("{e}");
                                let _ = self.ui.send(UIUpdate::JavaDownloadProgress(
                                    false,
                                    0.0,
                                    String::new(),
                                ));
                                let (msgid, detail) = e.ui_msg();
                                self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                            }
                        }
                        Err(e) => {
                            error!("{e}");
                            let _ = self.ui.send(UIUpdate::JavaDownloadProgress(
                                false,
                                0.0,
                                String::new(),
                            ));
                            let (msgid, detail) = e.ui_msg();
                            self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                        }
                    }
                },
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
                    match self.games.handle_download_status(&info) {
                        Ok(Some(group)) => {
                            if self
                                .pending_modpack_install
                                .as_ref()
                                .is_some_and(|p| p.taskset_id == info.id)
                                && let Some(pending) = self.pending_modpack_install.take()
                                && let Err(e) = self
                                    .finish_modpack_install(
                                        group,
                                        pending.archive_path,
                                        pending.manifest,
                                    )
                                    .await
                            {
                                error!("{e}");
                                let (msgid, detail) = e.ui_msg();
                                self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                            }
                        }
                        Ok(None) => {
                            if matches!(
                                info.status,
                                downloader::taskset::TaskSetStatus::Failed
                                    | downloader::taskset::TaskSetStatus::Cancelled
                                    | downloader::taskset::TaskSetStatus::Completed(_)
                            ) && self
                                .pending_modpack_install
                                .as_ref()
                                .is_some_and(|p| p.taskset_id == info.id)
                            {
                                self.pending_modpack_install = None;
                            }
                        }
                        Err(e) => {
                            if self
                                .pending_modpack_install
                                .as_ref()
                                .is_some_and(|p| p.taskset_id == info.id)
                            {
                                self.pending_modpack_install = None;
                            }
                            error!("{e}");
                            let (msgid, detail) = e.ui_msg();
                            self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                        }
                    }
                    match info.status {
                        downloader::taskset::TaskSetStatus::Completed(_) => {
                            if let Some(archive_path) =
                                self.pending_modpack_downloads.remove(&info.id)
                                && let Err(e) = self.start_modpack_install(archive_path).await
                            {
                                error!("{e}");
                                let (msgid, detail) = e.ui_msg();
                                self.ui.send(UIUpdate::ShowMsgBox(msgid, detail))?;
                            }
                        }
                        downloader::taskset::TaskSetStatus::Failed
                        | downloader::taskset::TaskSetStatus::Cancelled => {
                            self.pending_modpack_downloads.remove(&info.id);
                        }
                        _ => {}
                    }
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
