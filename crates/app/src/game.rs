//! 游戏版本管理：版本列表、添加游戏（含 Fabric/Quilt/Forge/NeoForge 安装）与相关界面状态

use downloader::{TaskSetStatusInfo, taskset::TaskSetStatus};
use frontend::{
    MsgID, UIUpdate,
    forms::FormUpdate,
    game::{InstanceAction, ModType},
};
use log::error;
use mc::{
    MCInstallation,
    download::{MirrorConfig, TaskInfo as LoaderTaskInfo},
    manifest::{
        Fabric, Forge, MCDL, download_fabric_with_mirrors, download_forge,
        download_mc_with_mirrors, download_quilt_with_mirrors, installed_profile,
        list_fabric_with_mirrors, list_game_with_mirrors, list_neoforge_with_mirrors,
        list_quilt_with_mirrors, neoforge_installer,
    },
};
use std::{
    fs::{create_dir_all, exists, remove_dir_all},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    LauncherError,
    java::JavaManager,
    mods,
    resources::{InstanceInfo, instance_info},
    tasks::TaskManager,
    ui::UiSender,
    version::{
        ConfigMC, VersionManager, frontend_fabric, frontend_forge, frontend_mc_config,
        frontend_mc_dl, frontend_mc_info, frontend_mc_type,
    },
};

struct CacheData {
    dl_mc_list: Option<Vec<MCDL>>,
    /// MC 版本 -> Fabric 列表
    dl_fabric_list: Option<(String, Vec<Fabric>)>,
    /// MC 版本 -> Forge 列表
    dl_forge_list: Option<(String, Vec<Forge>)>,
    /// MC 版本 -> Quilt loader 版本列表
    dl_quilt_list: Option<(String, Vec<String>)>,
    /// MC 版本 -> NeoForge 版本列表
    dl_neoforge_list: Option<(String, Vec<String>)>,
}

impl CacheData {
    fn new() -> Self {
        Self {
            dl_fabric_list: None,
            dl_forge_list: None,
            dl_quilt_list: None,
            dl_neoforge_list: None,
            dl_mc_list: None,
        }
    }

    fn clear(&mut self) {
        self.dl_mc_list = None;
        self.dl_fabric_list = None;
        self.dl_forge_list = None;
        self.dl_quilt_list = None;
        self.dl_neoforge_list = None;
    }
}

/// 选择的行号仅对页面实际展示过的列表有效。下载失败重试时也不能用新列表解释旧行号。
fn i_selected_loader<'a, T>(
    cache: &'a Option<(String, Vec<T>)>,
    version: &str,
    index: u32,
) -> Result<&'a T, LauncherError> {
    cache
        .as_ref()
        .filter(|(cached, _)| cached == version)
        .and_then(|(_, list)| list.get(index as usize))
        .ok_or(LauncherError::OutOfRange)
}

/// 等待安装器完成的待添加版本
struct PendingInstaller {
    /// 下载任务集 id
    id: String,
    /// 安装成功后要加入版本列表的安装信息（version 在安装完成后回填）
    installation: MCInstallation,
    upgrade: Option<String>,
    succeeded: Arc<AtomicBool>,
    /// 安装器写出的版本目录候选 id
    candidates: Vec<String>,
    /// 安装器继承的原版版本
    mc_version: String,
    /// 安装器临时目录，结束后删除
    temp_dir: PathBuf,
    /// 安装器写入的游戏目录
    game_path: PathBuf,
}

/// 整合包加载器安装结果：目标 profile 已就绪，或已启动后台安装任务集等待完成。
pub enum ModpackLoaderInstall {
    Ready(String),
    Pending(String),
}

/// 解析实例下常用子目录路径
pub fn resolve_instance_folder(game_dir: &Path, folder: frontend::game::InstanceFolder) -> PathBuf {
    use frontend::game::InstanceFolder;
    match folder {
        InstanceFolder::GameDir => game_dir.to_path_buf(),
        InstanceFolder::Mods => game_dir.join("mods"),
        InstanceFolder::Shaderpacks => game_dir.join("shaderpacks"),
        InstanceFolder::Resourcepacks => game_dir.join("resourcepacks"),
        InstanceFolder::Logs => game_dir.join("logs"),
        InstanceFolder::CrashReports => game_dir.join("crash-reports"),
    }
}

/// 确保目标目录存在（拒绝软链接）并调用系统文件管理器打开。
pub fn open_instance_folder(
    game_dir: &Path,
    folder: frontend::game::InstanceFolder,
) -> Result<PathBuf, LauncherError> {
    let dir = resolve_instance_folder(game_dir, folder);
    if let Ok(meta) = std::fs::symlink_metadata(&dir)
        && meta.file_type().is_symlink()
    {
        return Err(LauncherError::Mod(format!(
            "Refusing to open symlink directory: {}",
            dir.display()
        )));
    }
    create_dir_all(&dir)?;
    let abs = std::path::absolute(&dir)?;
    #[cfg(target_os = "windows")]
    let status = Command::new("explorer").arg(&abs).spawn();
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(&abs).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = Command::new("xdg-open").arg(&abs).spawn();
    status?;
    Ok(abs)
}

/// 由界面配置构造要加入版本列表的安装项
fn i_installation(
    config: &frontend::game::MCConfig,
    version: String,
    game_type: mc::MCType,
) -> MCInstallation {
    MCInstallation {
        instance_id: None,
        loader_profile: None,
        icon: (!config.icon.trim().is_empty()).then(|| config.icon.trim().to_string()),
        description: config.description.clone(),
        game_args: config.game_args.clone(),
        game_type,
        height: config.height,
        java_index: if config.java_index >= 0 {
            Some(config.java_index as u32)
        } else {
            None
        },
        jvm_args: config.jvm_args.clone(),
        separated: config.separated,
        version,
        width: config.width,
        wrapper: config.wrapper.clone(),
        xms: config.xms.clone(),
        xmx: config.xmx.clone(),
    }
}

pub struct GameManager {
    cache: CacheData,
    /// 等待安装器完成的待添加版本
    pending_installer: Option<PendingInstaller>,
    ui: UiSender,
    versions: VersionManager,
}

impl GameManager {
    pub fn new(config: ConfigMC, ui: UiSender) -> Result<Self, LauncherError> {
        Ok(Self {
            cache: CacheData::new(),
            pending_installer: None,
            ui,
            versions: VersionManager::new(config)?,
        })
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    pub fn resolve_java_indices(&mut self, java: &JavaManager) {
        self.versions.resolve_java_indices(java);
    }

    /// 游戏目录变更后重新扫描版本列表、重新匹配 Java 并刷新界面
    pub fn reload_for_config(&mut self, java: &JavaManager) -> Result<(), LauncherError> {
        let cfg = self.versions.get_config().clone();
        self.versions.reload_path(cfg)?;
        self.resolve_java_indices(java);
        self.clear_cache();
        self.refresh_ui_version_list()
    }

    /// Java 列表变更后，按旧索引到新索引的映射修正所有版本引用的 Java
    pub fn remap_java_indices(&mut self, index_map: &[Option<u32>]) -> Result<(), LauncherError> {
        self.versions.remap_java_indices(index_map)
    }

    pub fn version(&self, index: u32) -> &MCInstallation {
        self.versions.get(index)
    }

    pub fn version_count(&self) -> usize {
        self.versions.get_version_list().len()
    }

    pub fn version_manager_mut(&mut self) -> &mut VersionManager {
        &mut self.versions
    }

    pub fn get_config(&self) -> &ConfigMC {
        self.versions.get_config()
    }

    pub fn active_versions(&self) -> impl Iterator<Item = &MCInstallation> {
        self.versions
            .get_version_list()
            .iter()
            .enumerate()
            .filter(|(i, _)| self.versions.active(*i as u32))
            .map(|(_, v)| v)
    }

    pub fn refresh_ui_version_list(&self) -> Result<(), LauncherError> {
        let list: Vec<_> = self
            .active_versions()
            .cloned()
            .map(frontend_mc_info)
            .collect();
        let current = self
            .versions
            .get_version_list()
            .get(self.versions.get_current_index() as usize);
        let selected = current
            .map(MCInstallation::key)
            .and_then(|key| list.iter().position(|item| item.id == key))
            .unwrap_or(0);
        self.ui.send(UIUpdate::SetGameList(list))?;
        self.ui.send(UIUpdate::SetGameIndex(selected as u32))
    }

    pub fn switch_current(&mut self, index: u32) -> Result<(), LauncherError> {
        self.versions.set_current_index(index)
    }

    // 安装器可能在编辑或确认删除期间改变排序，不能沿用打开页面时的行号。
    pub fn i_version_index(&self, name: &str) -> Result<u32, LauncherError> {
        self.versions
            .get_version_list()
            .iter()
            .position(|v| v.key() == name)
            .map(|index| index as u32)
            .filter(|index| self.versions.active(*index))
            .ok_or(LauncherError::OutOfRange)
    }

    pub fn instance(&self, id: &str) -> Result<InstanceInfo, LauncherError> {
        Ok(instance_info(
            self.version(self.i_version_index(id)?),
            &self.get_config().path,
        ))
    }

    pub fn create_instance(&mut self, group: &str, pattern: &str) -> Result<(), LauncherError> {
        let source = self.i_version_index(group)?;
        self.versions.add_auto_instance(source, pattern)?;
        self.refresh_ui_version_list()
    }

    pub fn duplicate_instance(&mut self, source: &str, pattern: &str) -> Result<(), LauncherError> {
        let index = self.i_version_index(source)?;
        self.versions.duplicate_instance(index, pattern)?;
        self.refresh_ui_version_list()
    }

    pub fn manage_instance(
        &mut self,
        id: &str,
        action: InstanceAction,
    ) -> Result<(), LauncherError> {
        let info = self.instance(id)?;
        let kind = match action {
            InstanceAction::Toggle(kind, file) => {
                mods::change_content(&info.game_dir, kind, &file, false)?;
                kind
            }
            InstanceAction::Delete(kind, file) => {
                mods::change_content(&info.game_dir, kind, &file, true)?;
                kind
            }
            InstanceAction::Refresh(kind) => kind,
            InstanceAction::OpenFolder(folder) => {
                open_instance_folder(&info.game_dir, folder)?;
                return Ok(());
            }
            InstanceAction::Update(_) | InstanceAction::Dependencies(_) => {
                return Err(LauncherError::OutOfRange);
            }
        };
        self.ui.send(UIUpdate::Instance(
            id.to_owned(),
            kind,
            mods::list_content(&info.game_dir, kind)?,
        ))
    }

    pub fn del_version(&mut self, group: &str) -> Result<(), LauncherError> {
        self.versions.del_version(group)?;
        self.refresh_ui_version_list()
    }

    pub fn del_game(&mut self, name: &str) -> Result<(), LauncherError> {
        let index = self.i_version_index(name)?;
        self.versions.del(index)?;
        self.refresh_ui_version_list()
    }

    /// 添加版本；已存在同名版本时保持原配置，避免添加原版 + mod 版时产生重复项
    fn add_installation(&mut self, installation: MCInstallation) -> Result<(), LauncherError> {
        if self.versions.contains(&installation.version) {
            return Ok(());
        }
        self.versions.add(&installation)
    }

    pub fn edit_game(
        &mut self,
        name: &str,
        new_name: String,
        installation: frontend::game::MCConfig,
    ) -> Result<(), LauncherError> {
        let index = self.i_version_index(name)?;
        let mut version = self.versions.get(index).clone();
        if version.instance_id.is_some() {
            version.instance_id = Some(new_name);
        }
        version.icon =
            (!installation.icon.trim().is_empty()).then(|| installation.icon.trim().to_string());
        version.description = installation.description;
        version.game_args = installation.game_args;
        version.height = installation.height;
        version.java_index = if installation.java_index >= 0 {
            Some(installation.java_index as u32)
        } else {
            None
        };
        version.jvm_args = installation.jvm_args;
        version.separated = version.instance_id.is_some() || installation.separated;
        version.width = installation.width;
        version.wrapper = installation.wrapper;
        version.xms = installation.xms;
        version.xmx = installation.xmx;
        self.versions.edit(index, version)?;
        self.refresh_ui_version_list()
    }

    pub fn game_settings(
        &self,
        name: &str,
        editing: bool,
        game_path: &Path,
        java: &JavaManager,
    ) -> Result<FormUpdate, LauncherError> {
        let mut profile = name;
        let config = if editing {
            let installation = self.version(self.i_version_index(name)?);
            profile = installation.profile();
            frontend_mc_config(installation.clone())
        } else {
            let defaults = self.versions.get_config();
            frontend::game::MCConfig {
                icon: String::new(),
                description: String::new(),
                game_args: Vec::new(),
                height: defaults.height,
                java_index: java.get_default().map(|i| i as i32).unwrap_or(-1),
                jvm_args: Vec::new(),
                separated: true,
                width: defaults.width,
                wrapper: defaults.wrapper.clone(),
                xms: defaults.xms.clone(),
                xmx: defaults.xmx.clone(),
            }
        };
        Ok(FormUpdate::Settings(
            Box::new(config),
            java.info_list(game_path, Some(profile)),
        ))
    }

    pub async fn add_game_list(
        &mut self,
        filter: Option<frontend::game::MCType>,
        game_path: &Path,
        mirrors: &MirrorConfig,
    ) -> Result<FormUpdate, LauncherError> {
        let list = match &self.cache.dl_mc_list {
            Some(list) => list,
            None => self
                .cache
                .dl_mc_list
                .insert(list_game_with_mirrors(game_path, mirrors).await?),
        };
        let versions = list
            .iter()
            .filter(|v| {
                filter
                    .as_ref()
                    .is_none_or(|t| frontend_mc_type(v.game_type.clone()) == *t)
            })
            .cloned()
            .map(frontend_mc_dl)
            .collect();
        Ok(FormUpdate::Versions(versions))
    }

    pub async fn add_mod_list(
        &mut self,
        version: String,
        kind: ModType,
        mirrors: &MirrorConfig,
    ) -> Result<FormUpdate, LauncherError> {
        match kind {
            ModType::Fabric => {
                let list = match &self.cache.dl_fabric_list {
                    Some((cached, list)) if cached == &version && !list.is_empty() => list.clone(),
                    _ => {
                        let list = list_fabric_with_mirrors(&version, mirrors).await?;
                        self.cache.dl_fabric_list = Some((version, list.clone()));
                        list
                    }
                };
                Ok(FormUpdate::Fabric(
                    list.into_iter().map(frontend_fabric).collect(),
                ))
            }
            ModType::Forge => {
                let list = match &self.cache.dl_forge_list {
                    Some((cached, list)) if cached == &version && !list.is_empty() => list.clone(),
                    _ => {
                        let list = mc::manifest::list_forge(&version).await?;
                        self.cache.dl_forge_list = Some((version, list.clone()));
                        list
                    }
                };
                Ok(FormUpdate::Forge(
                    list.into_iter().map(frontend_forge).collect(),
                ))
            }
            ModType::Quilt => {
                let list = match &self.cache.dl_quilt_list {
                    Some((cached, list)) if cached == &version && !list.is_empty() => list.clone(),
                    _ => {
                        let list = list_quilt_with_mirrors(&version, mirrors).await?;
                        self.cache.dl_quilt_list = Some((version, list.clone()));
                        list
                    }
                };
                Ok(FormUpdate::Loaders(list))
            }
            ModType::NeoForge => {
                let list = match &self.cache.dl_neoforge_list {
                    Some((cached, list)) if cached == &version && !list.is_empty() => list.clone(),
                    _ => {
                        let list = list_neoforge_with_mirrors(&version, mirrors).await?;
                        self.cache.dl_neoforge_list = Some((version, list.clone()));
                        list
                    }
                };
                Ok(FormUpdate::Loaders(list))
            }
        }
    }

    /// 启动 mod loader 安装器：下载安装器，下载完成后在游戏目录内无人值守运行。
    /// 安装结果在 `handle_download_status` 中按安装器写出的 profile 校验。
    #[allow(clippy::too_many_arguments)]
    fn start_installer(
        &mut self,
        taskset: String,
        candidates: Vec<String>,
        mc_version: &str,
        task_info: LoaderTaskInfo,
        upgrade: Option<&str>,
        config: &frontend::game::MCConfig,
        game_type: mc::MCType,
        game_path: &Path,
        java: &JavaManager,
        tasks: &TaskManager,
    ) -> Result<(), LauncherError> {
        if self.pending_installer.is_some() {
            return Err(LauncherError::DownloadFailed(String::from(
                "another mod loader installation is still running",
            )));
        }

        if let Some(group) = upgrade
            && let Some(id) = installed_profile(game_path, &candidates, mc_version)
        {
            return self.i_finish_loader(Some(group), i_installation(config, id, game_type));
        }
        // 安装器按相对路径解析目标目录，必须用绝对路径并以其为工作目录。
        let game_path = std::path::absolute(game_path)?;
        let jar_path = std::path::absolute(&task_info.save_path)?;
        let temp_dir = jar_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| game_path.clone());
        create_dir_all(&temp_dir)?;

        let java_path = if config.java_index >= 0 {
            java.get_java_path_by_index(config.java_index as u32)?
        } else {
            PathBuf::from("java")
        };
        let sha1_url = Some(format!("{}.sha1", task_info.url));

        let game_dir = game_path.clone();
        let installer = jar_path.clone();
        let succeeded = Arc::new(AtomicBool::new(false));
        let result = succeeded.clone();
        let run = move || match Command::new(&java_path)
            .current_dir(&game_dir)
            .arg("-jar")
            .arg(&installer)
            .arg("--installClient")
            .arg(&game_dir)
            .status()
        {
            Ok(status) if status.success() => result.store(true, Ordering::Release),
            Ok(status) => error!("Mod loader installer exited with {status}."),
            Err(e) => error!("Failed to run mod loader installer. Reason: {e}."),
        };

        let mut task = downloader::task::TaskInfo::new(
            task_info.url,
            jar_path,
            task_info.sha1,
            sha1_url,
            None,
            Some(Box::new(run)),
            None,
            None,
        );
        task.expected_size = task_info.size;

        tasks.downloader().add_taskset(taskset.clone(), vec![task]);
        tasks.downloader().start_taskset(taskset.clone())?;

        // 记录待添加的安装信息，安装成功后再加入版本列表
        self.pending_installer = Some(PendingInstaller {
            id: taskset.clone(),
            upgrade: upgrade.map(str::to_owned),
            succeeded,
            installation: i_installation(config, String::new(), game_type),
            candidates,
            mc_version: mc_version.to_owned(),
            temp_dir,
            game_path,
        });
        self.ui.send(UIUpdate::ShowForgeDownloadDialog(taskset))
    }

    fn i_finish_loader(
        &mut self,
        group: Option<&str>,
        installation: MCInstallation,
    ) -> Result<(), LauncherError> {
        if let Some(group) = group {
            let index = self.i_version_index(group)?;
            self.versions.switch_loader(index, &installation.version)?;
        } else {
            self.add_installation(installation)?;
        }
        self.refresh_ui_version_list()
    }

    pub fn upgrading(&self, group: &str) -> bool {
        self.pending_installer
            .as_ref()
            .and_then(|p| p.upgrade.as_deref())
            == Some(group)
    }

    fn i_upgrade_source(&self, group: &str) -> Result<(String, ModType), LauncherError> {
        let default = self.version(self.i_version_index(group)?);
        if default.instance_id.is_some() || self.upgrading(group) {
            return Err(LauncherError::FileBusy);
        }
        let info = self.instance(group)?;
        let loader = match info.loader.as_deref() {
            Some("fabric") => ModType::Fabric,
            Some("quilt") => ModType::Quilt,
            Some("forge") => ModType::Forge,
            Some("neoforge") => ModType::NeoForge,
            _ => return Err(LauncherError::GameConfigError),
        };
        Ok((
            info.mc_version.ok_or(LauncherError::GameConfigError)?,
            loader,
        ))
    }

    pub async fn list_upgrades(
        &mut self,
        group: &str,
        mirrors: &MirrorConfig,
    ) -> Result<FormUpdate, LauncherError> {
        let (mc, kind) = self.i_upgrade_source(group)?;
        self.cache.clear();
        self.add_mod_list(mc, kind, mirrors).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn install_upgrade(
        &mut self,
        group: &str,
        index: u32,
        game_path: &Path,
        java: &JavaManager,
        tasks: &TaskManager,
        mirrors: &MirrorConfig,
    ) -> Result<(), LauncherError> {
        let (mc, kind) = self.i_upgrade_source(group)?;
        let default = self.version(self.i_version_index(group)?).clone();
        let config = frontend_mc_config(default.clone());
        let vanilla = i_installation(&config, mc, default.game_type);
        self.i_install_loader(
            vanilla,
            kind,
            index,
            config,
            game_path,
            java,
            tasks,
            Some(group),
            mirrors,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn add_game(
        &mut self,
        name: &str,
        mod_type: Option<ModType>,
        mod_index: u32,
        config: frontend::game::MCConfig,
        game_path: &Path,
        java: &JavaManager,
        tasks: &TaskManager,
        mirrors: &MirrorConfig,
    ) -> Result<(), LauncherError> {
        let version = self
            .cache
            .dl_mc_list
            .as_ref()
            .and_then(|list| list.iter().find(|v| v.version == name))
            .ok_or(LauncherError::OutOfRange)?
            .clone();
        let ver_type = version.game_type.clone();

        // 判断原版是否已下载，未下载则先下载
        let mc_json_path = game_path
            .join("versions")
            .join(&version.version)
            .join(format!("{}.json", version.version));
        if !exists(&mc_json_path)? {
            download_mc_with_mirrors(game_path, version.clone(), mirrors).await?;
        }

        let vanilla = i_installation(&config, version.version.clone(), ver_type.clone());

        self.add_installation(vanilla.clone())?;
        self.refresh_ui_version_list()?;
        if let Some(filter) = mod_type {
            self.i_install_loader(
                vanilla, filter, mod_index, config, game_path, java, tasks, None, mirrors,
            )
            .await?;
        }
        self.cache.clear();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn i_install_loader(
        &mut self,
        version: MCInstallation,
        filter: ModType,
        mod_index: u32,
        config: frontend::game::MCConfig,
        game_path: &Path,
        java: &JavaManager,
        tasks: &TaskManager,
        upgrade: Option<&str>,
        mirrors: &MirrorConfig,
    ) -> Result<(), LauncherError> {
        let name = version.version.as_str();
        let ver_type = version.game_type.clone();
        match filter {
            ModType::Fabric => {
                let fabric = i_selected_loader(&self.cache.dl_fabric_list, name, mod_index)?;

                let mod_version = format!(
                    "fabric-loader-{fabric_version}-{mc_version}",
                    fabric_version = fabric.loader_version,
                    mc_version = version.version,
                );

                download_fabric_with_mirrors(game_path, name, fabric.clone(), mirrors).await?;
                self.i_finish_loader(upgrade, i_installation(&config, mod_version, ver_type))?;
            }
            ModType::Quilt => {
                let loader = i_selected_loader(&self.cache.dl_quilt_list, name, mod_index)?;

                // Quilt 无独立安装环节，profile json 就是安装结果
                let mod_version =
                    download_quilt_with_mirrors(game_path, name, loader, mirrors).await?;
                self.i_finish_loader(upgrade, i_installation(&config, mod_version, ver_type))?;
            }
            ModType::Forge => {
                let forge = i_selected_loader(&self.cache.dl_forge_list, name, mod_index)?.clone();

                if !MCInstallation::valid_id(&forge.version)
                    || (!forge.branch.is_empty() && !MCInstallation::valid_id(&forge.branch))
                {
                    return Err(LauncherError::GameConfigError);
                }
                let task_info = download_forge(&version.version, forge.clone(), "{forge_source}");
                // 现代 Forge 用 `-forge-`，旧版安装器写出 `-Forge<ver>-<mc>`
                let candidates = vec![
                    format!(
                        "{mc}-forge-{forge}",
                        mc = version.version,
                        forge = forge.version
                    ),
                    format!(
                        "{mc}-Forge{forge}-{mc}",
                        mc = version.version,
                        forge = forge.version
                    ),
                    format!(
                        "{mc}-forge{forge}-{mc}",
                        mc = version.version,
                        forge = forge.version
                    ),
                ];
                let taskset = format!(
                    "{mc}-forge-{forge}",
                    mc = version.version,
                    forge = forge.version
                );

                self.start_installer(
                    taskset,
                    candidates,
                    &version.version,
                    task_info,
                    upgrade,
                    &config,
                    ver_type,
                    game_path,
                    java,
                    tasks,
                )?;
            }
            ModType::NeoForge => {
                let neoforge =
                    i_selected_loader(&self.cache.dl_neoforge_list, name, mod_index)?.clone();

                let (mod_version, task_info) = neoforge_installer(&version.version, &neoforge)?;
                let taskset = format!("{mc}-{mod_version}", mc = version.version);

                self.start_installer(
                    taskset,
                    vec![mod_version],
                    &version.version,
                    task_info,
                    upgrade,
                    &config,
                    ver_type,
                    game_path,
                    java,
                    tasks,
                )?;
            }
        }

        self.cache.clear();
        Ok(())
    }

    /// 确保指定基础版本组已在版本列表中登记并开启版本隔离（缺失时自动匹配最佳 Java）。
    pub fn ensure_version_registered(
        &mut self,
        group: &str,
        game_type: mc::MCType,
        java: &JavaManager,
    ) -> Result<(), LauncherError> {
        if !self.versions.contains(group) {
            let defaults = self.versions.get_config();
            let java_index = java.find_best_java_index(
                crate::java::min_java_version_for_mc(group, &defaults.path).as_ref(),
            );
            let installation = MCInstallation {
                instance_id: None,
                loader_profile: None,
                icon: None,
                description: String::new(),
                game_args: Vec::new(),
                game_type,
                height: defaults.height,
                java_index,
                jvm_args: Vec::new(),
                separated: true,
                version: group.to_owned(),
                width: defaults.width,
                wrapper: defaults.wrapper.clone(),
                xms: defaults.xms.clone(),
                xmx: defaults.xmx.clone(),
            };
            self.versions.add(&installation)?;
        } else {
            self.versions.ensure_isolated_default(group)?;
        }
        self.refresh_ui_version_list()
    }

    /// 为整合包启动 Forge / NeoForge 安装器；若目标 profile 已存在则直接登记并返回 Ready(id)。
    #[allow(clippy::too_many_arguments)]
    pub fn start_modpack_installer(
        &mut self,
        mc_version: &str,
        loader: &crate::modpack::ModpackLoader,
        game_type: mc::MCType,
        game_path: &Path,
        java: &JavaManager,
        tasks: &TaskManager,
    ) -> Result<ModpackLoaderInstall, LauncherError> {
        use crate::modpack::ModpackLoader;
        let (taskset, candidates, task_info) = match loader {
            ModpackLoader::Forge(ver) => {
                if !MCInstallation::valid_id(ver) {
                    return Err(LauncherError::GameConfigError);
                }
                let forge = Forge {
                    version: ver.clone(),
                    branch: String::new(),
                    modified: String::new(),
                };
                let task_info = download_forge(mc_version, forge, "{forge_source}");
                let candidates = vec![
                    format!("{mc_version}-forge-{ver}"),
                    format!("{mc_version}-Forge{ver}-{mc_version}"),
                    format!("{mc_version}-forge{ver}-{mc_version}"),
                ];
                let taskset = format!("modpack-{mc_version}-forge-{ver}");
                (taskset, candidates, task_info)
            }
            ModpackLoader::NeoForge(ver) => {
                let (mod_version, task_info) = neoforge_installer(mc_version, ver)?;
                let taskset = format!("modpack-{mc_version}-{mod_version}");
                (taskset, vec![mod_version], task_info)
            }
            _ => return Err(LauncherError::GameConfigError),
        };

        if let Some(id) = installed_profile(game_path, &candidates, mc_version) {
            self.ensure_version_registered(&id, game_type, java)?;
            return Ok(ModpackLoaderInstall::Ready(id));
        }

        let defaults = self.versions.get_config();
        let java_index = java
            .find_best_java_index(
                crate::java::min_java_version_for_mc(mc_version, game_path).as_ref(),
            )
            .map(|i| i as i32)
            .unwrap_or(-1);
        let config = frontend::game::MCConfig {
            icon: String::new(),
            description: String::new(),
            game_args: Vec::new(),
            height: defaults.height,
            java_index,
            jvm_args: Vec::new(),
            separated: true,
            width: defaults.width,
            wrapper: defaults.wrapper.clone(),
            xms: defaults.xms.clone(),
            xmx: defaults.xmx.clone(),
        };
        self.start_installer(
            taskset.clone(),
            candidates,
            mc_version,
            task_info,
            None,
            &config,
            game_type,
            game_path,
            java,
            tasks,
        )?;
        Ok(ModpackLoaderInstall::Pending(taskset))
    }

    /// 在指定基础版本组下创建具名隔离实例，返回 `(key, game_dir)`。
    pub fn create_modpack_instance(
        &mut self,
        group: &str,
        base_name: &str,
        description: &str,
    ) -> Result<(String, PathBuf), LauncherError> {
        let key = self
            .versions
            .create_named_instance(group, base_name, description)?;
        self.refresh_ui_version_list()?;
        let info = self.instance(&key)?;
        Ok((key, info.game_dir))
    }

    /// 处理 mod loader 安装任务集的进度与结果；成功登记新版本时返回其 id。
    pub fn handle_download_status(
        &mut self,
        info: &TaskSetStatusInfo,
    ) -> Result<Option<String>, LauncherError> {
        let Some(pending) = &self.pending_installer else {
            return Ok(None);
        };
        if pending.id != info.id {
            return Ok(None);
        }

        let mut installed_id = None;
        match info.status {
            TaskSetStatus::Downloading(downloaded, total) => {
                let progress = if total != 0 {
                    downloaded as f32 / total as f32
                } else {
                    0.0
                };
                self.ui.send(UIUpdate::SetForgeDownloadProgress(progress))?;
                // 下载完成，正在运行 Forge 安装程序
                if total != 0 && downloaded >= total {
                    self.ui.send(UIUpdate::SetForgeDownloadInstalling(true))?;
                }
            }
            TaskSetStatus::Pending(_) => {
                self.ui.send(UIUpdate::SetForgeDownloadProgress(0.0))?;
            }
            TaskSetStatus::Completed(_) => {
                // 下载完成不代表安装成功：安装器可能因 Java 版本、权限或网络失败，
                // 只有它真的写出继承原版的 profile 时才登记版本。
                let pending = self
                    .pending_installer
                    .take()
                    .ok_or(LauncherError::Unknown)?;
                let _ = remove_dir_all(&pending.temp_dir);
                match installed_profile(
                    &pending.game_path,
                    &pending.candidates,
                    &pending.mc_version,
                )
                .filter(|_| {
                    pending.succeeded.load(Ordering::Acquire)
                        && std::path::absolute(&self.get_config().path)
                            .is_ok_and(|root| root == pending.game_path)
                }) {
                    Some(id) => {
                        let mut installation = pending.installation;
                        installation.version = id.clone();
                        self.ui.send(UIUpdate::QuitForgeDownloadDialog)?;
                        self.i_finish_loader(pending.upgrade.as_deref(), installation)?;
                        installed_id = Some(id);
                    }
                    None => {
                        self.ui.send(UIUpdate::QuitForgeDownloadDialog)?;
                        let detail = format!(
                            "installer wrote no profile inheriting {}; expected one of: {}; game dir: {}",
                            pending.mc_version,
                            pending.candidates.join(", "),
                            pending.game_path.display(),
                        );
                        self.ui
                            .send(UIUpdate::ShowMsgBox(MsgID::LoaderInstallFailed, detail))?;
                    }
                }
            }
            TaskSetStatus::Failed | TaskSetStatus::Cancelled => {
                if let Some(pending) = self.pending_installer.take() {
                    let _ = remove_dir_all(&pending.temp_dir);
                }
                self.ui.send(UIUpdate::QuitForgeDownloadDialog)?;
            }
            TaskSetStatus::Paused(downloaded, total) => {
                let progress = if total != 0 {
                    downloaded as f32 / total as f32
                } else {
                    0.0
                };
                self.ui.send(UIUpdate::SetForgeDownloadProgress(progress))?;
            }
        }
        Ok(installed_id)
    }

    pub fn cancel_forge_download(&mut self, tasks: &TaskManager) -> Result<(), LauncherError> {
        if let Some(pending) = self.pending_installer.take() {
            tasks.cancel(pending.id);
            let _ = remove_dir_all(&pending.temp_dir);
        }
        self.ui.send(UIUpdate::QuitForgeDownloadDialog)
    }

    pub fn hide_forge_download_dialog(&self) -> Result<(), LauncherError> {
        self.ui.send(UIUpdate::QuitForgeDownloadDialog)
    }
}
