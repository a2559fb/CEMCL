//! 启动器配置：config.json 的读取、应用与保存

use downloader::{Config as DownloaderConfig, DownloadManager};
use log::warn;
use serde_json::json;
use std::{collections::HashMap, fs, path::PathBuf};

use crate::{
    LauncherError,
    version::{ConfigMC, VersionManager},
};

#[derive(Clone)]
pub struct ConfigGeneral {
    /// 启动后关闭启动器
    pub close_after_launch: bool,
    /// .minecraft路径
    pub game_path: PathBuf,
    /// 进度显示方式
    pub progress_mode: frontend::ProgressMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigDL {
    /// assets下载源
    pub assets_source: String,
    /// 下载时的最大并发数量
    pub concurrency: u32,
    /// Fabric下载源
    pub fabric_source: String,
    /// Forge下载源
    pub forge_source: String,
    /// NeoForge Maven 仓库根（含 releases 路径）
    pub neoforge_source: String,
    /// MC本体下载源
    pub game_source: String,
    /// libraries下载源
    pub libraries_source: String,
    /// 全局网络代理（支持 http/https/socks5/socks5h，空串表示直连）
    pub proxy: String,
}

impl ConfigDL {
    pub fn official() -> Self {
        Self::default()
    }

    pub fn bmclapi() -> Self {
        Self {
            assets_source: String::from("https://bmclapi2.bangbang93.com/assets"),
            concurrency: 10,
            fabric_source: String::from("https://bmclapi2.bangbang93.com/maven"),
            forge_source: String::from("https://bmclapi2.bangbang93.com"),
            neoforge_source: String::from("https://bmclapi2.bangbang93.com/maven"),
            game_source: String::from("https://bmclapi2.bangbang93.com"),
            libraries_source: String::from("https://bmclapi2.bangbang93.com/maven"),
            proxy: String::new(),
        }
    }

    pub fn to_mc_mirrors(&self) -> mc::download::MirrorConfig {
        mc::download::MirrorConfig {
            game_source: self.game_source.clone(),
            assets_source: self.assets_source.clone(),
            libraries_source: self.libraries_source.clone(),
            fabric_source: self.fabric_source.clone(),
            forge_source: self.forge_source.clone(),
            neoforge_source: self.neoforge_source.clone(),
        }
    }

    pub fn mirrors_from_downloader(cfg: &DownloaderConfig) -> mc::download::MirrorConfig {
        let def = ConfigDL::default();
        let get = |k: &str, fallback: &str| {
            cfg.mirrors
                .get(k)
                .cloned()
                .unwrap_or_else(|| fallback.to_string())
        };
        mc::download::MirrorConfig {
            game_source: get("game_source", &def.game_source),
            assets_source: get("assets_source", &def.assets_source),
            libraries_source: get("libraries_source", &def.libraries_source),
            fabric_source: get("fabric_source", &def.fabric_source),
            forge_source: get("forge_source", &def.forge_source),
            neoforge_source: get("neoforge_source", &def.neoforge_source),
        }
    }
}

fn official_mirrors_map() -> HashMap<String, String> {
    let official = ConfigDL::official();
    let mut map = HashMap::new();
    map.insert("assets_source".to_string(), official.assets_source);
    map.insert("fabric_source".to_string(), official.fabric_source);
    map.insert("forge_source".to_string(), official.forge_source);
    map.insert("neoforge_source".to_string(), official.neoforge_source);
    map.insert("game_source".to_string(), official.game_source);
    map.insert("libraries_source".to_string(), official.libraries_source);
    map
}

impl From<ConfigDL> for DownloaderConfig {
    fn from(value: ConfigDL) -> Self {
        let mut map = HashMap::new();
        map.insert("assets_source".to_string(), value.assets_source);
        map.insert("fabric_source".to_string(), value.fabric_source);
        map.insert("forge_source".to_string(), value.forge_source);
        map.insert("neoforge_source".to_string(), value.neoforge_source);
        map.insert("game_source".to_string(), value.game_source);
        map.insert("libraries_source".to_string(), value.libraries_source);
        Self {
            concurrency: value.concurrency,
            mirrors: map,
            fallback_mirrors: official_mirrors_map(),
        }
    }
}

impl From<DownloaderConfig> for ConfigDL {
    fn from(value: DownloaderConfig) -> Self {
        let def = ConfigDL::default();
        let get = |k: &str, fallback: String| value.mirrors.get(k).cloned().unwrap_or(fallback);
        Self {
            concurrency: value.concurrency,
            assets_source: get("assets_source", def.assets_source),
            fabric_source: get("fabric_source", def.fabric_source),
            forge_source: get("forge_source", def.forge_source),
            neoforge_source: get("neoforge_source", def.neoforge_source),
            game_source: get("game_source", def.game_source),
            libraries_source: get("libraries_source", def.libraries_source),
            proxy: String::new(),
        }
    }
}

impl From<frontend::ConfigDL> for ConfigDL {
    fn from(value: frontend::ConfigDL) -> Self {
        Self {
            assets_source: value.assets_source,
            concurrency: value.concurrency,
            fabric_source: value.fabric_source,
            forge_source: value.forge_source,
            neoforge_source: value.neoforge_source,
            game_source: value.game_source,
            libraries_source: value.libraries_source,
            proxy: value.proxy,
        }
    }
}

impl From<frontend::ConfigGeneral> for ConfigGeneral {
    fn from(value: frontend::ConfigGeneral) -> Self {
        Self {
            close_after_launch: value.close_after_launch,
            game_path: PathBuf::from(value.game_path),
            progress_mode: value.progress_mode,
        }
    }
}

impl From<frontend::ConfigMC> for ConfigMC {
    fn from(value: frontend::ConfigMC) -> Self {
        Self {
            height: value.height,
            path: PathBuf::from(value.path),
            width: value.width,
            wrapper: value.wrapper,
            xms: value.xms,
            xmx: value.xmx,
        }
    }
}

impl From<ConfigDL> for frontend::ConfigDL {
    fn from(value: ConfigDL) -> Self {
        Self {
            assets_source: value.assets_source,
            concurrency: value.concurrency,
            fabric_source: value.fabric_source,
            forge_source: value.forge_source,
            neoforge_source: value.neoforge_source,
            game_source: value.game_source,
            libraries_source: value.libraries_source,
            proxy: value.proxy,
        }
    }
}

impl From<ConfigGeneral> for frontend::ConfigGeneral {
    fn from(value: ConfigGeneral) -> Self {
        Self {
            close_after_launch: value.close_after_launch,
            game_path: value.game_path.to_string_lossy().into_owned(),
            progress_mode: value.progress_mode,
        }
    }
}

impl From<ConfigMC> for frontend::ConfigMC {
    fn from(value: ConfigMC) -> Self {
        Self {
            height: value.height,
            path: value.path.to_string_lossy().into_owned(),
            width: value.width,
            wrapper: value.wrapper,
            xms: value.xms,
            xmx: value.xmx,
        }
    }
}

impl Default for ConfigGeneral {
    fn default() -> Self {
        ConfigGeneral {
            close_after_launch: false,
            game_path: PathBuf::from(".minecraft"),
            progress_mode: frontend::ProgressMode::BySize,
        }
    }
}

impl Default for ConfigDL {
    fn default() -> Self {
        ConfigDL {
            assets_source: String::from(mc::download::OFFICIAL_ASSETS_SOURCE),
            concurrency: 10,
            fabric_source: String::from(mc::download::OFFICIAL_FABRIC_SOURCE),
            forge_source: String::from(mc::download::OFFICIAL_FORGE_SOURCE),
            neoforge_source: String::from(mc::download::OFFICIAL_NEOFORGE_SOURCE),
            game_source: String::from(mc::download::OFFICIAL_GAME_SOURCE),
            libraries_source: String::from(mc::download::OFFICIAL_LIBRARIES_SOURCE),
            proxy: String::new(),
        }
    }
}

/// 全局配置（config.json），并把修改应用到下载器/版本管理器
pub struct ConfigManager {
    general: ConfigGeneral,
    proxy: String,
}

impl ConfigManager {
    /// 读取 config.json，同时返回下载与版本配置
    pub fn load() -> Result<(Self, ConfigDL, ConfigMC), LauncherError> {
        if !fs::exists("config.json")? {
            ConfigManager::i_save_config(
                ConfigGeneral::default(),
                ConfigDL::default(),
                ConfigMC::default(),
            )?;
            return Ok((
                Self {
                    general: ConfigGeneral::default(),
                    proxy: String::new(),
                },
                ConfigDL::default(),
                ConfigMC::default(),
            ));
        }

        let mut config_dl = ConfigDL::default();
        let mut config_general = ConfigGeneral::default();
        let mut config_mc = ConfigMC::default();
        let json: serde_json::Value =
            serde_json::from_str(fs::read_to_string("config.json")?.as_str())?;

        let read_str = |key: &str, default: String| -> String {
            match json[key].as_str() {
                Some(val) => val.to_string(),
                None => {
                    warn!("config.json missing or invalid `{key}`, using default.");
                    default
                }
            }
        };
        let read_optional_str = |key: &str| -> String {
            json.get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let read_u32 = |key: &str, default: u32| -> u32 {
            match json[key].as_u64() {
                Some(val) => val as u32,
                None => {
                    warn!("config.json missing or invalid `{key}`, using default.");
                    default
                }
            }
        };
        let read_bool = |key: &str, default: bool| -> bool {
            match json[key].as_bool() {
                Some(val) => val,
                None => {
                    warn!("config.json missing or invalid `{key}`, using default.");
                    default
                }
            }
        };

        config_dl.assets_source = read_str("assets_source", config_dl.assets_source);
        config_general.close_after_launch =
            read_bool("close_after_launch", config_general.close_after_launch);
        config_dl.concurrency = read_u32("concurrency", config_dl.concurrency).max(1);
        config_dl.fabric_source = read_str("fabric_source", config_dl.fabric_source);
        config_dl.forge_source = read_str("forge_source", config_dl.forge_source);
        config_dl.neoforge_source = read_str("neoforge_source", config_dl.neoforge_source);
        config_dl.proxy = read_optional_str("proxy");
        config_general.game_path = PathBuf::from(read_str(
            "game_path",
            config_general.game_path.to_string_lossy().into_owned(),
        ));
        config_mc.path = config_general.game_path.clone();
        config_general.progress_mode = match json["progress_mode"].as_str() {
            Some("ByNumber") => frontend::ProgressMode::ByNumber,
            Some("Both") => frontend::ProgressMode::Both,
            _ => frontend::ProgressMode::BySize,
        };
        config_dl.game_source = read_str("game_source", config_dl.game_source);
        config_mc.height = read_u32("height", config_mc.height);
        config_dl.libraries_source = read_str("libraries_source", config_dl.libraries_source);
        config_mc.width = read_u32("width", config_mc.width);
        config_mc.wrapper = read_str("wrapper", config_mc.wrapper);
        config_mc.xms = read_str("xms", config_mc.xms);
        config_mc.xmx = read_str("xmx", config_mc.xmx);

        Ok((
            Self {
                general: config_general,
                proxy: config_dl.proxy.clone(),
            },
            config_dl,
            config_mc,
        ))
    }

    pub fn general(&self) -> &ConfigGeneral {
        &self.general
    }

    pub fn proxy(&self) -> &str {
        &self.proxy
    }

    /// 应用设置页的修改，并写回 config.json
    pub fn apply(
        &mut self,
        config: frontend::Config,
        downloader: &mut DownloadManager,
        versions: &mut VersionManager,
    ) -> Result<(), LauncherError> {
        let dl = ConfigDL::from(config.dl);
        // 校验代理格式，非法时拒绝保存以避免写入损坏配置；错误不泄露代理 URL 或凭据
        if !dl.proxy.trim().is_empty() {
            utils::validate_proxy_url(&dl.proxy)?;
        }
        self.general = config.general.into();
        self.proxy = dl.proxy.trim().to_string();
        downloader.set_config(dl.into());
        // The settings page edits general.game_path. Instance management must use the
        // same root as resource downloads and launching, even before a restart.
        let mut mc = ConfigMC::from(config.mc);
        mc.path.clone_from(&self.general.game_path);
        // 输入过程中（如清空准备重填）保留上一个有效的 xms/xmx，不把非法值写入配置
        if crate::memory::validate_memory_pair(&mc.xms, &mc.xmx, false).is_err() {
            let prev = versions.get_config();
            mc.xms.clone_from(&prev.xms);
            mc.xmx.clone_from(&prev.xmx);
        } else {
            mc.xms = mc.xms.trim().to_string();
            mc.xmx = mc.xmx.trim().to_string();
        }
        versions.set_config(mc);
        self.save(downloader, versions)
    }

    pub fn save(
        &self,
        downloader: &DownloadManager,
        versions: &VersionManager,
    ) -> Result<(), LauncherError> {
        let mut dl: ConfigDL = downloader.get_config().clone().into();
        dl.proxy = self.proxy.clone();
        ConfigManager::i_save_config(self.general.clone(), dl, versions.get_config().clone())
    }

    fn i_save_config(
        config: ConfigGeneral,
        config_dl: ConfigDL,
        config_mc: ConfigMC,
    ) -> Result<(), LauncherError> {
        let json = json!(
            {
                "assets_source": config_dl.assets_source,
                "close_after_launch": config.close_after_launch,
                "concurrency": config_dl.concurrency,
                "fabric_source": config_dl.fabric_source,
                "forge_source": config_dl.forge_source,
                "neoforge_source": config_dl.neoforge_source,
                "game_path": config.game_path.to_string_lossy(),
                "game_source": config_dl.game_source,
                "height": config_mc.height,
                "libraries_source": config_dl.libraries_source,
                "proxy": config_dl.proxy,
                "progress_mode": match config.progress_mode {
                    frontend::ProgressMode::BySize => "BySize",
                    frontend::ProgressMode::ByNumber => "ByNumber",
                    frontend::ProgressMode::Both => "Both",
                },
                "width": config_mc.width,
                "wrapper": config_mc.wrapper,
                "xms": config_mc.xms,
                "xmx": config_mc.xmx,
            }
        );
        fs::write("config.json", json.to_string())?;
        Ok(())
    }
}
