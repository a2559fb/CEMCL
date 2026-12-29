//! Settings Page

use crate::ui;

/// 原生文件/目录选择器的用途
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseTarget {
    GamePath,
    JavaHome,
    InstanceIcon(String),
    ImportModpack,
    ExportGameLog,
}

/// 启动器更新检查状态
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available { version: String, url: String },
    Failed,
}

/// 校验 JVM 内存参数并返回错误码（0=正常，1=xms 非法，2=xmx 非法，3=xms>xmx）
pub fn validate_memory_code(xms: &str, xmx: &str, allow_empty: bool) -> i32 {
    fn parse_mb(raw: &str) -> Option<u64> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let last = trimmed.as_bytes().last().copied()?;
        let (digits, unit) = if last.is_ascii_alphabetic() {
            (&trimmed[..trimmed.len() - 1], last.to_ascii_uppercase())
        } else {
            (trimmed, b'B')
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: u64 = digits.parse().ok()?;
        if value == 0 {
            return None;
        }
        let mb = match unit {
            b'G' => value.checked_mul(1024)?,
            b'M' => value,
            b'K' => value.div_ceil(1024),
            b'B' => value.div_ceil(1024 * 1024),
            _ => return None,
        };
        (mb > 0).then_some(mb)
    }

    let xms = xms.trim();
    let xmx = xmx.trim();
    let xms_mb = if xms.is_empty() && allow_empty {
        None
    } else {
        match parse_mb(xms) {
            Some(v) => Some(v),
            None => return 1,
        }
    };
    let xmx_mb = if xmx.is_empty() && allow_empty {
        None
    } else {
        match parse_mb(xmx) {
            Some(v) => Some(v),
            None => return 2,
        }
    };
    if let (Some(min), Some(max)) = (xms_mb, xmx_mb)
        && min > max
    {
        return 3;
    }
    0
}

/// 进度显示方式
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProgressMode {
    /// 按大小
    BySize,
    /// 按数量
    ByNumber,
    /// 均显示
    Both,
}

#[derive(Clone)]
pub struct ConfigGeneral {
    /// 启动后关闭启动器
    pub close_after_launch: bool,
    /// .minecraft路径
    pub game_path: String,
    /// 进度显示方式
    pub progress_mode: ProgressMode,
}

#[derive(Clone)]
pub struct ConfigDL {
    /// assets下载源
    pub assets_source: String,
    /// 下载时的最大并发数量
    pub concurrency: u32,
    /// Fabric下载源
    pub fabric_source: String,
    /// Forge下载源
    pub forge_source: String,
    /// NeoForge下载源
    pub neoforge_source: String,
    /// MC本体下载源
    pub game_source: String,
    /// libraries下载源
    pub libraries_source: String,
    /// 全局网络代理
    pub proxy: String,
}

#[derive(Clone)]
pub struct ConfigMC {
    /// 默认游戏窗口高度
    pub height: u32,
    /// 默认游戏窗口宽度
    pub width: u32,
    /// 封装器
    pub wrapper: String,
    /// 默认JVM最小内存
    pub xms: String,
    /// 默认JVM最大内存
    pub xmx: String,
    /// MC Path
    pub path: String,
}

/// 启动器配置
#[derive(Clone)]
pub struct Config {
    /// 通用
    pub general: ConfigGeneral,
    /// 下载
    pub dl: ConfigDL,
    /// MC
    pub mc: ConfigMC,
}

impl From<ui::ConfigDL> for ConfigDL {
    fn from(value: ui::ConfigDL) -> Self {
        Self {
            assets_source: value.assets_source.into(),
            concurrency: value.concurrency as u32,
            fabric_source: value.fabric_source.into(),
            forge_source: value.forge_source.into(),
            game_source: value.game_source.into(),
            neoforge_source: value.neoforge_source.into(),
            libraries_source: value.libraries_source.into(),
            proxy: value.proxy.into(),
        }
    }
}

impl From<ui::ConfigGeneral> for ConfigGeneral {
    fn from(value: ui::ConfigGeneral) -> Self {
        Self {
            close_after_launch: value.close_after_launch,
            game_path: value.game_path.into(),
            progress_mode: match value.progress_mode {
                1 => ProgressMode::ByNumber,
                2 => ProgressMode::Both,
                _ => ProgressMode::BySize,
            },
        }
    }
}

impl From<ui::ConfigMC> for ConfigMC {
    fn from(value: ui::ConfigMC) -> Self {
        Self {
            height: value.height as u32,
            width: value.width as u32,
            wrapper: value.wrapper.into(),
            xms: value.xms.into(),
            xmx: value.xmx.into(),
            path: value.path.into(),
        }
    }
}

impl From<ui::Config> for Config {
    fn from(value: ui::Config) -> Self {
        Self {
            dl: value.dl.into(),
            general: value.general.into(),
            mc: value.mc.into(),
        }
    }
}

impl From<ConfigDL> for ui::ConfigDL {
    fn from(value: ConfigDL) -> Self {
        Self {
            assets_source: value.assets_source.into(),
            concurrency: value.concurrency as i32,
            fabric_source: value.fabric_source.into(),
            forge_source: value.forge_source.into(),
            game_source: value.game_source.into(),
            neoforge_source: value.neoforge_source.into(),
            libraries_source: value.libraries_source.into(),
            proxy: value.proxy.into(),
        }
    }
}

impl From<ConfigGeneral> for ui::ConfigGeneral {
    fn from(value: ConfigGeneral) -> Self {
        Self {
            close_after_launch: value.close_after_launch,
            game_path: value.game_path.into(),
            progress_mode: match value.progress_mode {
                ProgressMode::BySize => 0,
                ProgressMode::ByNumber => 1,
                ProgressMode::Both => 2,
            },
        }
    }
}

impl From<ConfigMC> for ui::ConfigMC {
    fn from(value: ConfigMC) -> Self {
        Self {
            height: value.height as i32,
            width: value.width as i32,
            wrapper: value.wrapper.into(),
            xms: value.xms.into(),
            xmx: value.xmx.into(),
            path: value.path.into(),
        }
    }
}

impl From<Config> for ui::Config {
    fn from(value: Config) -> Self {
        Self {
            dl: value.dl.into(),
            general: value.general.into(),
            mc: value.mc.into(),
        }
    }
}
