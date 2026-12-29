use std::path::{Path, PathBuf};

/// Minecraft Installation
#[derive(Clone)]
pub struct MCInstallation {
    /// 自定义实例名称；物理版本没有独立的实例名称。
    pub instance_id: Option<String>,
    /// Active loader profile, independent of the stable version group and its data directory.
    pub loader_profile: Option<String>,

    /// 自定义实例图标路径（相对启动器工作目录，如 `instance_icons/<uuid>.png`）
    pub icon: Option<String>,

    /// 备注
    pub description: String,

    /// MC自定义参数
    pub game_args: Vec<String>,

    /// 游戏类型，直接填入启动参数
    pub game_type: MCType,

    /// 窗口高度
    pub height: u32,

    /// java 列表中的索引，None 表示未选择
    pub java_index: Option<u32>,

    /// JVM自定义参数
    pub jvm_args: Vec<String>,

    /// 版本隔离
    pub separated: bool,

    /// 游戏版本，直接填入启动参数
    pub version: String,

    /// 窗口宽度
    pub width: u32,

    /// 封装器
    pub wrapper: String,

    /// xms参数
    pub xms: String,

    /// xmx参数
    pub xmx: String,
}

impl MCInstallation {
    pub fn profile(&self) -> &str {
        self.loader_profile.as_deref().unwrap_or(&self.version)
    }

    /// Stable command and persistence key. Neither component may contain `/`.
    pub fn key(&self) -> String {
        match &self.instance_id {
            Some(name) => format!("{}/{name}", self.version),
            None => self.version.clone(),
        }
    }

    /// Local name only; not unique across groups.
    pub fn id(&self) -> &str {
        self.instance_id.as_deref().unwrap_or(&self.version)
    }

    pub fn game_dir(&self, game_path: &Path) -> PathBuf {
        match &self.instance_id {
            Some(id) => game_path.join("instances").join(&self.version).join(id),
            None if self.separated => game_path.join("versions").join(&self.version),
            None => game_path.to_path_buf(),
        }
    }

    /// 配置可跨平台迁移，目录名不能含路径分隔符或 Windows 设备名。
    pub fn valid_id(id: &str) -> bool {
        if id.is_empty()
            || id.trim() != id
            || id.ends_with('.')
            || id.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || id.chars().any(char::is_control)
        {
            return false;
        }
        let stem = id
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum MCType {
    Release,
    Snapshot,
    OldAlpha,
    OldBeta,
}

impl MCType {
    pub fn as_str(&self) -> &str {
        match self {
            MCType::OldAlpha => "old_alpha",
            MCType::OldBeta => "old_beta",
            MCType::Release => "release",
            MCType::Snapshot => "snapshot",
        }
    }
}
