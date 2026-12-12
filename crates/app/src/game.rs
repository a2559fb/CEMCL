//! 游戏版本管理：版本列表、添加游戏（含 Fabric/Quilt/Forge/NeoForge 安装）与相关界面状态

use downloader::{TaskSetStatusInfo, taskset::TaskSetStatus};
use frontend::{MsgID, UIUpdate, game::ModType};
use log::error;
use mc::{
    MCInstallation,
    download::TaskInfo as LoaderTaskInfo,
    manifest::{
        Fabric, Forge, MCDL, download_fabric, download_forge, download_mc, download_quilt,
        installed_profile, list_neoforge, list_quilt, neoforge_installer,
    },
};
use std::{
    fs::{create_dir_all, exists, remove_dir_all},
    path::{Path, PathBuf},
    process::Command,
};

use crate::{
    LauncherError,
    config::ConfigManager,
    java::JavaManager,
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
}

/// 等待安装器完成的待添加版本
struct PendingInstaller {
    /// 下载任务集 id
    id: String,
    /// 安装成功后要加入版本列表的安装信息（version 在安装完成后回填）
    installation: MCInstallation,
    /// 安装器写出的版本目录候选 id
    candidates: Vec<String>,
    /// 安装器继承的原版版本
    mc_version: String,
    /// 安装器临时目录，结束后删除
    temp_dir: PathBuf,
    /// 安装器写入的游戏目录
    game_path: PathBuf,
}

/// 由界面配置构造要加入版本列表的安装项
fn i_installation(
    config: &frontend::game::MCConfig,
    version: String,
    game_type: mc::MCType,
) -> MCInstallation {
    MCInstallation {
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

    pub fn resolve_java_indices(&mut self, java: &JavaManager) {
        self.versions.resolve_java_indices(java);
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

    pub fn refresh_ui_version_list(&self) -> Result<(), LauncherError> {
        self.ui.send(UIUpdate::SetGameList(
            self.versions
                .get_version_list()
                .iter()
                .map(|v| frontend_mc_info(v.clone()))
                .collect(),
        ))?;
        self.ui
            .send(UIUpdate::SetGameIndex(self.versions.get_current_index()))
    }

    pub fn switch_current(&mut self, index: u32) -> Result<(), LauncherError> {
        self.versions.set_current_index(index)
    }

    pub fn del_game(&mut self, index: u32) -> Result<(), LauncherError> {
        self.versions.del(index)?;
        self.refresh_ui_version_list()?;
        self.ui.send(UIUpdate::QuitEditGameDialog)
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
        index: u32,
        installation: frontend::game::MCConfig,
    ) -> Result<(), LauncherError> {
        let mut version = self.versions.get(index).clone();
        version.description = installation.description;
        version.game_args = installation.game_args;
        version.height = installation.height;
        version.java_index = if installation.java_index >= 0 {
            Some(installation.java_index as u32)
        } else {
            None
        };
        version.jvm_args = installation.jvm_args;
        version.separated = installation.separated;
        version.width = installation.width;
        version.wrapper = installation.wrapper;
        version.xms = installation.xms;
        version.xmx = installation.xmx;
        self.versions.edit(index, version)?;
        self.refresh_ui_version_list()?;
        self.ui.send(UIUpdate::QuitEditGameDialog)
    }

    pub fn get_edit_game_config(
        &self,
        index: u32,
        game_path: &Path,
        java: &JavaManager,
    ) -> Result<(), LauncherError> {
        let version = self.versions.get(index).clone();
        let java_list = java.info_list(game_path, Some(&version.version));
        self.ui
            .send(UIUpdate::SetEditGameConfig(frontend::game::MCConfig {
                java_index: version.java_index.map(|i| i as i32).unwrap_or(-1),
                ..frontend_mc_config(version)
            }))?;
        self.ui
            .send(UIUpdate::SetEditGameJavaList(java_list.clone()))?;
        self.ui.send(UIUpdate::SetJavaList(java_list))
    }

    pub fn get_edit_game_version(&self, index: u32) -> Result<(), LauncherError> {
        self.ui.send(UIUpdate::SetEditGameVersion(
            self.versions.get(index).version.clone(),
        ))
    }

    pub fn add_game_default(
        &self,
        config: &ConfigManager,
        java: &JavaManager,
    ) -> Result<(), LauncherError> {
        let config_mc = self.versions.get_config();
        let java_list = java.info_list(&config.general().game_path, None);
        let java_index = java.get_default().map(|i| i as i32).unwrap_or(-1);
        self.ui
            .send(UIUpdate::SetAddGameDefault(frontend::game::MCConfig {
                description: String::new(),
                game_args: Vec::new(),
                height: config_mc.height,
                java_index,
                jvm_args: Vec::new(),
                separated: false,
                width: config_mc.width,
                wrapper: config_mc.wrapper.clone(),
                xms: config_mc.xms.clone(),
                xmx: config_mc.xmx.clone(),
            }))?;
        self.ui
            .send(UIUpdate::SetAddGameJavaList(java_list.clone()))?;
        // Also send the Java list for the Java page table
        self.ui.send(UIUpdate::SetJavaList(java_list))
    }

    pub async fn add_game_java_list(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        mc_index: u32,
        game_path: &Path,
        java: &JavaManager,
    ) -> Result<(), LauncherError> {
        let mut list = if let Some(list) = &self.cache.dl_mc_list {
            list.clone()
        } else {
            let list = mc::manifest::list_game(game_path).await?;
            self.cache.dl_mc_list = Some(list.clone());
            list
        };

        if let Some(mc_type) = mc_type {
            list.retain(|v| frontend_mc_type(v.game_type.clone()) == mc_type);
        }

        if (mc_index as usize) < list.len() {
            let mc = &list[mc_index as usize];
            let java_list = java.info_list(game_path, Some(&mc.version));
            self.ui.send(UIUpdate::SetAddGameJavaList(java_list))?;
        }
        Ok(())
    }

    pub async fn add_game_list(
        &mut self,
        filter: Option<frontend::game::MCType>,
        combo_index: i32,
        game_path: &Path,
    ) -> Result<(), LauncherError> {
        let mut list = if let Some(list) = &self.cache.dl_mc_list {
            list.clone()
        } else {
            let list = mc::manifest::list_game(game_path).await?;
            self.cache.dl_mc_list = Some(list.clone());
            list
        };

        if let Some(mc_type) = filter {
            list.retain(|v| frontend_mc_type(v.game_type.clone()) == mc_type);
        }

        let dl_list = list.into_iter().map(frontend_mc_dl).collect();

        self.ui.send(UIUpdate::SetAddGameList(dl_list, combo_index))
    }

    pub async fn add_mod_list_fabric(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        index: u32,
        mc_combo: i32,
        mod_combo: i32,
        game_path: &Path,
    ) -> Result<(), LauncherError> {
        let mut list = if let Some(list) = &self.cache.dl_mc_list {
            list.clone()
        } else {
            let list = mc::manifest::list_game(game_path).await?;
            self.cache.dl_mc_list = Some(list.clone());
            list
        };

        if let Some(mc_type) = mc_type {
            list.retain(|v| frontend_mc_type(v.game_type.clone()) == mc_type);
        }

        let mc = list[index as usize].clone();

        let fabric_list = match &self.cache.dl_fabric_list {
            Some((cached_version, list)) if cached_version == &mc.version => list.clone(),
            _ => {
                let list = mc::manifest::list_fabric(&mc.version).await?;
                self.cache.dl_fabric_list = Some((mc.version.clone(), list.clone()));
                list
            }
        }
        .into_iter()
        .map(frontend_fabric)
        .collect();
        self.ui.send(UIUpdate::SetAddModListFabric(
            fabric_list,
            mc_combo,
            index,
            mod_combo,
        ))
    }

    pub async fn add_mod_list_forge(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        index: u32,
        mc_combo: i32,
        mod_combo: i32,
        game_path: &Path,
    ) -> Result<(), LauncherError> {
        let mut list = if let Some(list) = &self.cache.dl_mc_list {
            list.clone()
        } else {
            let list = mc::manifest::list_game(game_path).await?;
            self.cache.dl_mc_list = Some(list.clone());
            list
        };

        if let Some(mc_type) = mc_type {
            list.retain(|v| frontend_mc_type(v.game_type.clone()) == mc_type);
        }

        let mc = list[index as usize].clone();

        let forge_list = match &self.cache.dl_forge_list {
            Some((cached_version, list)) if cached_version == &mc.version => list.clone(),
            _ => {
                let list = mc::manifest::list_forge(&mc.version).await?;
                self.cache.dl_forge_list = Some((mc.version.clone(), list.clone()));
                list
            }
        }
        .into_iter()
        .map(frontend_forge)
        .collect();
        self.ui.send(UIUpdate::SetAddModListForge(
            forge_list, mc_combo, index, mod_combo,
        ))
    }

    /// 按 loader 类型获取版本列表（Fabric/Forge 保留原有命令，这里统一分发）
    pub async fn add_mod_list(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        index: u32,
        mc_combo: i32,
        mod_combo: i32,
        game_path: &Path,
        mod_type: ModType,
    ) -> Result<(), LauncherError> {
        match mod_type {
            ModType::Fabric => {
                self.add_mod_list_fabric(mc_type, index, mc_combo, mod_combo, game_path)
                    .await
            }
            ModType::Quilt => {
                self.add_mod_list_quilt(mc_type, index, mc_combo, mod_combo, game_path)
                    .await
            }
            ModType::Forge => {
                self.add_mod_list_forge(mc_type, index, mc_combo, mod_combo, game_path)
                    .await
            }
            ModType::NeoForge => {
                self.add_mod_list_neoforge(mc_type, index, mc_combo, mod_combo, game_path)
                    .await
            }
        }
    }

    pub async fn add_mod_list_quilt(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        index: u32,
        mc_combo: i32,
        mod_combo: i32,
        game_path: &Path,
    ) -> Result<(), LauncherError> {
        let mut list = if let Some(list) = &self.cache.dl_mc_list {
            list.clone()
        } else {
            let list = mc::manifest::list_game(game_path).await?;
            self.cache.dl_mc_list = Some(list.clone());
            list
        };

        if let Some(mc_type) = mc_type {
            list.retain(|v| frontend_mc_type(v.game_type.clone()) == mc_type);
        }

        let mc = list.get(index as usize).ok_or(LauncherError::OutOfRange)?;

        let quilt_list = match &self.cache.dl_quilt_list {
            Some((cached_version, list)) if cached_version == &mc.version => list.clone(),
            _ => {
                let list = list_quilt(&mc.version).await?;
                self.cache.dl_quilt_list = Some((mc.version.clone(), list.clone()));
                list
            }
        };
        self.ui.send(UIUpdate::SetAddModList(
            quilt_list, mc_combo, index, mod_combo,
        ))
    }

    pub async fn add_mod_list_neoforge(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        index: u32,
        mc_combo: i32,
        mod_combo: i32,
        game_path: &Path,
    ) -> Result<(), LauncherError> {
        let mut list = if let Some(list) = &self.cache.dl_mc_list {
            list.clone()
        } else {
            let list = mc::manifest::list_game(game_path).await?;
            self.cache.dl_mc_list = Some(list.clone());
            list
        };

        if let Some(mc_type) = mc_type {
            list.retain(|v| frontend_mc_type(v.game_type.clone()) == mc_type);
        }

        let mc = list.get(index as usize).ok_or(LauncherError::OutOfRange)?;

        let neoforge_list = match &self.cache.dl_neoforge_list {
            Some((cached_version, list)) if cached_version == &mc.version => list.clone(),
            _ => {
                let list = list_neoforge(&mc.version).await?;
                self.cache.dl_neoforge_list = Some((mc.version.clone(), list.clone()));
                list
            }
        };
        self.ui.send(UIUpdate::SetAddModList(
            neoforge_list,
            mc_combo,
            index,
            mod_combo,
        ))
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
        let run = move || match Command::new(&java_path)
            .current_dir(&game_dir)
            .arg("-jar")
            .arg(&installer)
            .arg("--installClient")
            .arg(&game_dir)
            .status()
        {
            Ok(status) if status.success() => {}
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
            id: taskset,
            installation: i_installation(config, String::new(), game_type),
            candidates,
            mc_version: mc_version.to_owned(),
            temp_dir,
            game_path,
        });
        Ok(())
    }

    pub async fn add_game(
        &mut self,
        mc_type: Option<frontend::game::MCType>,
        mc_index: u32,
        mod_type: Option<ModType>,
        mod_index: u32,
        config: frontend::game::MCConfig,
        game_path: &Path,
        java: &JavaManager,
        tasks: &TaskManager,
    ) -> Result<(), LauncherError> {
        let mut mc_list = if let Some(list) = self.cache.dl_mc_list.take() {
            list
        } else {
            mc::manifest::list_game(game_path).await?
        };

        if let Some(filter) = mc_type {
            mc_list.retain(|v| frontend_mc_type(v.game_type.clone()) == filter);
        }

        let version = mc_list[mc_index as usize].clone();
        let ver_type = version.game_type.clone();

        // 判断原版是否已下载，未下载则先下载
        let mc_json_path = game_path
            .join("versions")
            .join(&version.version)
            .join(format!("{}.json", version.version));
        if !exists(&mc_json_path)? {
            download_mc(game_path, version.clone()).await?;
        }

        let vanilla = i_installation(&config, version.version.clone(), ver_type.clone());

        if let Some(filter) = mod_type {
            // 两步执行：先添加原版，再添加 mod 版
            self.add_installation(vanilla)?;
            self.refresh_ui_version_list()?;

            match filter {
                ModType::Fabric => {
                    let mod_list = match self.cache.dl_fabric_list.take() {
                        Some((cached_version, list)) if cached_version == version.version => list,
                        _ => mc::manifest::list_fabric(&version.version).await?,
                    };

                    let fabric = &mod_list[mod_index as usize];

                    download_fabric(game_path, &version.version, fabric.clone()).await?;

                    let mod_version = format!(
                        "fabric-loader-{fabric_version}-{mc_version}",
                        fabric_version = fabric.loader_version,
                        mc_version = version.version,
                    );

                    // Fabric 无独立安装环节，直接添加
                    let installation = i_installation(&config, mod_version, ver_type);
                    self.add_installation(installation)?;
                    self.refresh_ui_version_list()?;
                    self.ui.send(UIUpdate::QuitAddGameDialog)?;
                }
                ModType::Quilt => {
                    let mod_list = match self.cache.dl_quilt_list.take() {
                        Some((cached_version, list)) if cached_version == version.version => list,
                        _ => list_quilt(&version.version).await?,
                    };

                    let loader = mod_list
                        .get(mod_index as usize)
                        .ok_or(LauncherError::OutOfRange)?;

                    // Quilt 无独立安装环节，profile json 就是安装结果
                    let mod_version = download_quilt(game_path, &version.version, loader).await?;

                    let installation = i_installation(&config, mod_version, ver_type);
                    self.add_installation(installation)?;
                    self.refresh_ui_version_list()?;
                    self.ui.send(UIUpdate::QuitAddGameDialog)?;
                }
                ModType::Forge => {
                    let mod_list = match self.cache.dl_forge_list.take() {
                        Some((cached_version, list)) if cached_version == version.version => list,
                        _ => mc::manifest::list_forge(&version.version).await?,
                    };

                    let forge = mod_list
                        .get(mod_index as usize)
                        .ok_or(LauncherError::OutOfRange)?
                        .clone();

                    let task_info =
                        download_forge(&version.version, forge.clone(), "{forge_source}");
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
                        &config,
                        ver_type,
                        game_path,
                        java,
                        tasks,
                    )?;

                    // 显示安装进度弹窗（技术 id，非用户文案）
                    self.ui.send(UIUpdate::ShowForgeDownloadDialog(format!(
                        "forge-{mc}-{forge}",
                        mc = version.version,
                        forge = forge.version,
                    )))?;
                    self.ui.send(UIUpdate::QuitAddGameDialog)?;
                }
                ModType::NeoForge => {
                    let mod_list = match self.cache.dl_neoforge_list.take() {
                        Some((cached_version, list)) if cached_version == version.version => list,
                        _ => list_neoforge(&version.version).await?,
                    };

                    let neoforge = mod_list
                        .get(mod_index as usize)
                        .ok_or(LauncherError::OutOfRange)?
                        .clone();

                    let (mod_version, task_info) = neoforge_installer(&version.version, &neoforge)?;
                    let taskset = format!("{mc}-{mod_version}", mc = version.version);

                    self.start_installer(
                        taskset,
                        vec![mod_version.clone()],
                        &version.version,
                        task_info,
                        &config,
                        ver_type,
                        game_path,
                        java,
                        tasks,
                    )?;

                    self.ui
                        .send(UIUpdate::ShowForgeDownloadDialog(mod_version))?;
                    self.ui.send(UIUpdate::QuitAddGameDialog)?;
                }
            }
        } else {
            // 无 mod loader，直接添加原版
            self.add_installation(vanilla)?;
            self.refresh_ui_version_list()?;
            self.ui.send(UIUpdate::QuitAddGameDialog)?;
        }

        Ok(())
    }

    /// 处理 mod loader 安装任务集的进度与结果
    pub fn handle_download_status(
        &mut self,
        info: &TaskSetStatusInfo,
    ) -> Result<(), LauncherError> {
        let Some(pending) = &self.pending_installer else {
            return Ok(());
        };
        if pending.id != info.id {
            return Ok(());
        }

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
                ) {
                    Some(id) => {
                        let mut installation = pending.installation;
                        installation.version = id;
                        self.add_installation(installation)?;
                        self.refresh_ui_version_list()?;
                        self.ui.send(UIUpdate::QuitForgeDownloadDialog)?;
                        self.ui.send(UIUpdate::QuitAddGameDialog)?;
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
        Ok(())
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
