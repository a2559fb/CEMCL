//! Java Manager
//! 管理Java安装列表，储存到java.json配置文件
//! 使用 java crate 中的 JavaInstallation 来解析和管理 Java 版本

use frontend::UIUpdate;
use java::java::JavaInstallation;
use log::warn;
use serde::Deserialize;
use serde_json::json;
use std::fs::{self, File, exists};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

use crate::{LauncherError, ui::UiSender};

/// 查找 PATH 中排在最前的 Java。标准安装直接从真实可执行文件定位，
/// 只有包装器等非标准布局才需要启动 JVM 获取 java.home。
pub async fn detect_path_java(path: &std::ffi::OsStr) -> Option<PathBuf> {
    let name = format!("java{}", std::env::consts::EXE_SUFFIX);
    for dir in std::env::split_paths(path) {
        let exe = dir.join(&name);
        let Ok(meta) = tokio::fs::metadata(&exe).await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                continue;
            }
        }

        let real = tokio::fs::canonicalize(&exe).await.ok()?;
        if let Some(bin) = real.parent()
            && bin.ends_with("bin")
            && let Some(home) = bin.parent()
            && tokio::fs::metadata(home.join("release"))
                .await
                .is_ok_and(|m| m.is_file())
        {
            return Some(home.to_owned());
        }

        // 保留包装器路径（某些版本管理器按 argv[0] 分发）；关窗时不要等子进程。
        let probe = Command::new(&exe)
            .args(["-XshowSettings:properties", "-version"])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = match tokio::time::timeout(Duration::from_secs(3), probe).await {
            Ok(Ok(output)) => output,
            Ok(Err(e)) => {
                warn!("Failed to probe Java on PATH: {e}");
                return None;
            }
            Err(_) => {
                warn!("Java probe on PATH timed out");
                return None;
            }
        };
        return String::from_utf8_lossy(&output.stderr)
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == "java.home" && !value.trim().is_empty())
                    .then(|| PathBuf::from(value.trim()))
            });
    }
    None
}

pub struct JavaManager {
    /// 默认使用的 Java 版本索引，None 表示未选择
    default: Option<u32>,
    /// Java 安装列表，按版本降序排列
    java_list: Vec<JavaInstallation>,
    /// 最近一次列表变更的索引映射：旧索引 -> 新索引。
    /// 启动时由 java.json 中记录的旧路径解析得到，供 VersionManager 修正各版本的 java_index。
    index_map: Vec<Option<u32>>,
    ui: UiSender,
}

impl JavaManager {
    pub fn new(ui: UiSender, path_java: Option<PathBuf>) -> Result<Self, LauncherError> {
        let mut candidates = Vec::new();
        if let Some(home) = std::env::var_os("JAVA_HOME").filter(|s| !s.is_empty()) {
            candidates.push(PathBuf::from(home));
        }
        candidates.extend(path_java);
        for root in i_standard_java_roots() {
            i_collect_java_candidates(&root, 4, &mut candidates);
        }
        Self::i_new(ui, candidates)
    }

    /// 使用外部提供的检测结果构造管理器，测试可借此排除本机环境。
    pub fn new_with_detected(
        update_sender: tokio::sync::mpsc::UnboundedSender<UIUpdate>,
        detected: Vec<JavaInstallation>,
    ) -> Result<Self, LauncherError> {
        let paths = detected.iter().map(|j| j.get_path().to_owned()).collect();
        Self::i_new(UiSender::new(update_sender), paths)
    }

    fn i_new(ui: UiSender, detected: Vec<PathBuf>) -> Result<Self, LauncherError> {
        let (loaded_default, old_paths) = JavaManager::i_load()?;

        // 保存项优先，同一安装只校验一次；旧路径仍用于重映射默认项和游戏引用。
        let candidates = old_paths.iter().cloned().chain(detected);
        let mut java_list = i_resolve_detected(candidates);

        JavaManager::sort(&mut java_list);

        let index_map = JavaManager::i_build_index_map(&old_paths, &java_list);
        let default = JavaManager::i_remap_index(loaded_default, &index_map);
        let manager = Self {
            default,
            java_list,
            index_map,
            ui,
        };

        // 删除失效项、合并检测结果或重新排序后写回
        if manager.default != loaded_default
            || manager
                .java_list
                .iter()
                .map(|j| j.get_path())
                .ne(old_paths.iter().map(|p| p.as_path()))
        {
            manager.save()?;
        }

        Ok(manager)
    }

    /// 取出最近一次列表变更的索引映射（旧索引 -> 新索引），用于同步各版本的 java_index
    pub fn take_index_map(&mut self) -> Vec<Option<u32>> {
        std::mem::take(&mut self.index_map)
    }

    /// 添加 Java 安装并刷新界面
    pub fn add_from_ui(&mut self, java_path: PathBuf) -> Result<(), LauncherError> {
        self.add(java_path)?;
        self.refresh_ui_list()?;
        self.refresh_ui_config()
    }

    /// 删除 Java 安装并刷新界面
    pub fn del_from_ui(&mut self, index: u32) -> Result<(), LauncherError> {
        self.del(index)?;
        self.refresh_ui_list()?;
        self.refresh_ui_config()
    }

    pub fn check(&self, java_path: PathBuf) -> (frontend::ui::JavaCheckResult, String) {
        use java::java::JavaInstallationError;
        match JavaInstallation::new(java_path) {
            Ok(installation) => (
                frontend::ui::JavaCheckResult::Detected,
                installation.get_version().to_string(),
            ),
            Err(e) => {
                let result = match e {
                    JavaInstallationError::PathIsEmpty => {
                        frontend::ui::JavaCheckResult::PathIsEmpty
                    }
                    JavaInstallationError::JavaExecutableNotFound => {
                        frontend::ui::JavaCheckResult::JavaExecutableNotFound
                    }
                    JavaInstallationError::ReleaseFileInvalid => {
                        frontend::ui::JavaCheckResult::ReleaseFileInvalid
                    }
                    JavaInstallationError::IOError(_)
                    | JavaInstallationError::InvalidVersionOutput(_) => {
                        frontend::ui::JavaCheckResult::IOError
                    }
                };
                (result, String::new())
            }
        }
    }

    pub fn set_default_from_ui(&mut self, index: i32) -> Result<(), LauncherError> {
        self.set_default(if index >= 0 { Some(index as u32) } else { None })
    }

    /// 构造 Java 列表；给出 MC 版本时标记是否满足该版本的最低 Java 要求
    pub fn info_list(&self, game_path: &Path, mc_version: Option<&str>) -> Vec<frontend::JavaInfo> {
        let min_java = mc_version.and_then(|version| min_java_version_for_mc(version, game_path));
        self.java_list
            .iter()
            .map(|j| {
                let compatible = match &min_java {
                    Some(min) if min.feature() <= 8 => {
                        j.get_version().feature() == min.feature() && j.get_version() >= min
                    }
                    Some(min) => j.get_version() >= min,
                    None => true,
                };
                frontend::JavaInfo {
                    version: j.get_version().to_string(),
                    path: j.get_path().to_string_lossy().into_owned(),
                    compatible,
                }
            })
            .collect()
    }

    pub fn refresh_ui_list(&self) -> Result<(), LauncherError> {
        self.ui
            .send(UIUpdate::SetJavaList(self.info_list(Path::new(""), None)))
    }

    fn refresh_ui_config(&self) -> Result<(), LauncherError> {
        self.ui
            .send(UIUpdate::SetJavaModel(self.info_list(Path::new(""), None)))?;
        self.ui.send(UIUpdate::SetJavaIndex(
            self.default.map(|i| i as i32).unwrap_or(-1),
        ))
    }

    /// 添加一个 Java 安装。如果路径（解析软链接后）已存在则忽略。
    pub fn add(&mut self, java_path: PathBuf) -> Result<(), LauncherError> {
        let java_path = JavaManager::i_canonical_path(&java_path);
        let old_paths = self.paths();
        if self.java_list.iter().any(|j| j.get_path() == java_path) {
            self.index_map = JavaManager::i_build_index_map(&old_paths, &self.java_list);
            return Ok(());
        }

        let installation = JavaInstallation::new(java_path)?;
        self.java_list.push(installation);
        JavaManager::sort(&mut self.java_list);
        self.i_remap(&old_paths);
        self.save()
    }

    /// 删除指定索引的 Java 安装
    pub fn del(&mut self, index: u32) -> Result<(), LauncherError> {
        if (index as usize) < self.java_list.len() {
            let old_paths = self.paths();
            self.java_list.remove(index as usize);
            self.i_remap(&old_paths);
            self.save()
        } else {
            Err(LauncherError::OutOfRange)
        }
    }

    pub fn get_java_list(&self) -> &Vec<JavaInstallation> {
        &self.java_list
    }

    pub fn get_default(&self) -> Option<u32> {
        self.default
    }

    pub fn set_default(&mut self, index: Option<u32>) -> Result<(), LauncherError> {
        if let Some(index) = index {
            if index as usize >= self.java_list.len() {
                return Err(LauncherError::OutOfRange);
            }
        }
        self.default = index;
        self.save()
    }

    /// 根据索引获取 java 可执行文件路径
    pub fn get_java_path_by_index(&self, index: u32) -> Result<PathBuf, LauncherError> {
        self.java_list
            .get(index as usize)
            .ok_or(LauncherError::OutOfRange)?
            .get_java_path()
            .map_err(|e| e.into())
    }

    /// 查找与指定目标主版本兼容的最佳 Java 索引。
    /// 1. 优先选择与要求主版本一致的最新补丁版本（如 MC 1.12.2 需要 Java 8 时选最新 Java 8）。
    /// 2. 要求 Java 8 及以下但本机未安装对应主版本时，不盲目回退到 Java 17/21（老版 MC 会崩溃）。
    /// 3. 要求 Java 9+ 且无精确主版本时，选择满足要求的最低兼容主版本（同主版本内取最新补丁）。
    pub fn find_best_java_index(
        &self,
        min_version: Option<&java::java_version::JavaVersion>,
    ) -> Option<u32> {
        let min = min_version?;
        let target_feature = min.feature();

        // java_list 已按版本降序排列，首次命中即为该主版本的最新补丁
        if let Some((i, _)) =
            self.java_list.iter().enumerate().find(|(_, j)| {
                j.get_version().feature() == target_feature && j.get_version() >= min
            })
        {
            return Some(i as u32);
        }

        if target_feature <= 8 {
            return None;
        }

        // 找满足 >= min 的最低主版本，并在该主版本中取最新补丁（最先出现的索引）
        let best_feature = self
            .java_list
            .iter()
            .filter(|j| j.get_version() >= min)
            .map(|j| j.get_version().feature())
            .min()?;

        self.java_list
            .iter()
            .enumerate()
            .find(|(_, j)| j.get_version().feature() == best_feature && j.get_version() >= min)
            .map(|(i, _)| i as u32)
    }

    /// 扫描指定根目录下的 Java 安装（支持单层子目录、macOS `Contents/Home` 及官启 runtime 嵌套结构）
    pub fn scan_java_dirs(roots: &[PathBuf]) -> Vec<JavaInstallation> {
        let mut candidates = Vec::new();
        for root in roots {
            i_collect_java_candidates(root, 4, &mut candidates);
        }
        i_resolve_detected(candidates)
    }

    /// 按版本降序排列（新的在前）
    fn sort(java_list: &mut [JavaInstallation]) {
        java_list.sort_by(|a, b| b.get_version().cmp(a.get_version()));
    }

    fn paths(&self) -> Vec<PathBuf> {
        self.java_list
            .iter()
            .map(|j| j.get_path().to_path_buf())
            .collect()
    }

    /// 解析软链接等别名，返回 Java 的实际安装路径；无法解析时保留原路径
    fn i_canonical_path(path: &Path) -> PathBuf {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    /// 旧列表路径 -> 新列表索引；按解析软链接后的实际路径匹配，旧项不存在时为 None
    fn i_build_index_map(old_paths: &[PathBuf], new_list: &[JavaInstallation]) -> Vec<Option<u32>> {
        old_paths
            .iter()
            .map(|path| {
                let canonical = JavaManager::i_canonical_path(path);
                new_list
                    .iter()
                    .position(|j| j.get_path() == canonical.as_path())
                    .map(|index| index as u32)
            })
            .collect()
    }

    fn i_remap_index(index: Option<u32>, index_map: &[Option<u32>]) -> Option<u32> {
        index.and_then(|index| index_map.get(index as usize).copied().flatten())
    }

    /// 列表变更后按路径更新 default，并记录旧索引到新索引的映射
    fn i_remap(&mut self, old_paths: &[PathBuf]) {
        let index_map = JavaManager::i_build_index_map(old_paths, &self.java_list);
        self.default = JavaManager::i_remap_index(self.default, &index_map);
        self.index_map = index_map;
    }

    fn save(&self) -> Result<(), LauncherError> {
        let paths: Vec<String> = self
            .java_list
            .iter()
            .map(|j| j.get_path().to_string_lossy().into_owned())
            .collect();
        let json = json!({
            "default": self.default,
            "java_list": paths,
        });
        fs::write("java.json", json.to_string())?;
        Ok(())
    }

    /// 读取 java.json 中记录的默认索引与路径列表（路径尚未校验）
    fn i_load() -> Result<(Option<u32>, Vec<PathBuf>), LauncherError> {
        if !exists("java.json")? {
            return Ok((None, Vec::new()));
        }

        let json = serde_json::from_str::<serde_json::Value>(&fs::read_to_string("java.json")?)?;

        let default = json["default"].as_u64().map(|v| v as u32);

        let paths = if let Some(array) = json["java_list"].as_array() {
            array
                .iter()
                .filter_map(|item| item.as_str().map(PathBuf::from))
                .collect()
        } else if let Some(array) = json.as_array() {
            // 兼容旧格式：直接是路径数组
            array
                .iter()
                .filter_map(|item| item.as_str().map(PathBuf::from))
                .collect()
        } else {
            warn!("java.json has unexpected format, starting fresh.");
            Vec::new()
        };

        Ok((default, paths))
    }
}

#[derive(Deserialize)]
struct VersionJavaField {
    #[serde(rename = "majorVersion")]
    major_version: Option<u64>,
}

#[derive(Deserialize)]
struct VersionJavaMeta {
    #[serde(rename = "javaVersion")]
    java_version: Option<VersionJavaField>,
    #[serde(rename = "inheritsFrom")]
    inherits_from: Option<String>,
}

fn i_resolve_detected(candidates: impl IntoIterator<Item = PathBuf>) -> Vec<JavaInstallation> {
    let mut detected = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in candidates {
        let path = JavaManager::i_canonical_path(&path);
        if !seen.insert(path.clone()) {
            continue;
        }
        match JavaInstallation::new(path.clone()) {
            Ok(installation) => detected.push(installation),
            Err(e) => warn!("Invalid Java at {}: {e:?}.", path.display()),
        }
    }
    detected
}

fn i_collect_java_candidates(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    if dir.join("release").is_file() {
        out.push(dir.to_path_buf());
        return;
    }
    // macOS JDK bundle: <name>.jdk/Contents/Home
    let mac_home = dir.join("Contents").join("Home");
    if mac_home.join("release").is_file() {
        out.push(mac_home);
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            i_collect_java_candidates(&path, depth - 1, out);
        }
    }
}

fn i_standard_java_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("runtimes")];

    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Ok(base) = std::env::var(env_key) {
                let base = PathBuf::from(base);
                for vendor in [
                    "Java",
                    "Eclipse Adoptium",
                    "AdoptOpenJDK",
                    "Zulu",
                    "Microsoft",
                    "BellSoft",
                    "Amazon Corretto",
                    "Semeru",
                ] {
                    roots.push(base.join(vendor));
                }
            }
        }
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            roots.push(
                PathBuf::from(local_app_data)
                    .join("Packages")
                    .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Local")
                    .join("runtime"),
            );
        }
    }

    #[cfg(target_os = "linux")]
    {
        roots.push(PathBuf::from("/usr/lib/jvm"));
        roots.push(PathBuf::from("/usr/lib64/jvm"));
        roots.push(PathBuf::from("/usr/java"));
    }

    #[cfg(target_os = "macos")]
    {
        roots.push(PathBuf::from("/Library/Java/JavaVirtualMachines"));
    }

    if let Some(home) = std::env::home_dir() {
        roots.push(home.join(".jdks"));
        roots.push(home.join(".sdkman").join("candidates").join("java"));
        #[cfg(target_os = "macos")]
        roots.push(
            home.join("Library")
                .join("Java")
                .join("JavaVirtualMachines"),
        );
        #[cfg(target_os = "linux")]
        roots.push(home.join(".minecraft").join("runtime"));
    }

    roots
}

fn i_min_java_from_profile(path: &Path, depth: u8) -> Option<::java::java_version::JavaVersion> {
    if depth == 0 {
        return None;
    }
    let file = File::open(path).ok()?;
    let meta: VersionJavaMeta = serde_json::from_reader(BufReader::new(file)).ok()?;
    if let Some(major) = meta.java_version.and_then(|j| j.major_version) {
        return Some(::java::java_version::JavaVersion::from(
            major.to_string().as_str(),
        ));
    }
    let parent = meta.inherits_from?;
    let parent_path = path
        .parent()?
        .parent()?
        .join(&parent)
        .join(format!("{parent}.json"));
    i_min_java_from_profile(&parent_path, depth - 1)
}

/// Determine the minimum Java version required for a given Minecraft version.
/// Reads the MC version JSON file (following `inheritsFrom` for mod loaders) to get `javaVersion.majorVersion`.
/// Falls back to version-based rules if the JSON cannot be read.
pub(crate) fn min_java_version_for_mc(
    mc_version: &str,
    game_path: &Path,
) -> Option<::java::java_version::JavaVersion> {
    // 优先直接读版本自身的 profile JSON 并沿 inheritsFrom 查找父版本要求
    let profile_path = game_path
        .join("versions")
        .join(mc_version)
        .join(format!("{mc_version}.json"));
    if let Some(min) = i_min_java_from_profile(&profile_path, 4) {
        return Some(min);
    }

    // profile 尚未写入时（如添加游戏阶段），回退到提取原版号并读原版 JSON 或按版本号规则推断
    let base_version = extract_mc_version(mc_version);
    if base_version != mc_version {
        let base_path = game_path
            .join("versions")
            .join(&base_version)
            .join(format!("{base_version}.json"));
        if let Some(min) = i_min_java_from_profile(&base_path, 4) {
            return Some(min);
        }
    }

    // Fallback: hardcoded rules based on MC version
    let parts: Vec<&str> = base_version.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let major: u32 = parts[0].parse().ok()?;
    let minor: u32 = parts[1].parse().ok()?;
    let patch: u32 = parts.get(2).and_then(|p| p.parse().ok()).unwrap_or(0);

    if major > 1 || (major == 1 && minor >= 21) || (major == 1 && minor == 20 && patch >= 5) {
        Some(::java::java_version::JavaVersion::from("21"))
    } else if major == 1 && minor >= 18 {
        Some(::java::java_version::JavaVersion::from("17"))
    } else if major == 1 && minor == 17 {
        Some(::java::java_version::JavaVersion::from("16"))
    } else {
        Some(::java::java_version::JavaVersion::from("1.8"))
    }
}

/// Extract the base Minecraft version from a modded version string.
/// e.g. "fabric-loader-0.16.10-1.21.5" -> "1.21.5"
///      "quilt-loader-0.27.1-1.21.1" -> "1.21.1"
///      "1.21.5-forge-52.0.0" -> "1.21.5"
///      "neoforge-21.1.90" -> "1.21.1"
///      "neoforge-26.1.0.5" -> "26.1"
fn extract_mc_version(version: &str) -> String {
    for prefix in ["fabric-loader-", "quilt-loader-"] {
        if let Some(rest) = version.strip_prefix(prefix) {
            if let Some(pos) = rest.rfind('-') {
                return rest[pos + 1..].to_string();
            }
            return rest.to_string();
        }
    }
    if let Some(pos) = version.find("-forge-") {
        return version[..pos].to_string();
    }
    if let Some(rest) = version.strip_prefix("neoforge-") {
        let mut parts = rest.split('.');
        if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
            if let (Ok(major), Ok(minor)) = (a.parse::<u32>(), b.parse::<u32>()) {
                return if major >= 26 {
                    format!("{major}.{minor}")
                } else if minor == 0 {
                    format!("1.{major}")
                } else {
                    format!("1.{major}.{minor}")
                };
            }
        }
    }
    version.to_string()
}
