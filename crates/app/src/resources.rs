//! 第三方资源（Mod/整合包/光影）：Modrinth、Modrinth 镜像（MCIM）与 CurseForge（MCIM 代理）
//!
//! 搜索结果与版本列表直接来自站点 API；下载任务交给 `TaskManager`，
//! 文件按资源类型放入所选实例的 `mods` / `shaderpacks` / `modpacks` 目录。

use downloader::task::TaskInfo;
use frontend::{
    UIUpdate,
    resources::{ResourceDetails, ResourceKind, ResourceProject, ResourceSource, ResourceVersion},
};
use mc::MCInstallation;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{File, create_dir_all},
    hash::Hash,
    io::BufReader,
    path::{Path, PathBuf},
    time::Duration,
};
use utils::http_client;

use crate::{LauncherError, tasks::TaskManager, ui::UiSender};

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
pub(crate) const MCIM_API: &str = "https://mod.mcimirror.top";
const CURSEFORGE_GAME_ID: &str = "432";
const CURSEFORGE_MOD_CLASS: &str = "6";
const CURSEFORGE_MODPACK_CLASS: &str = "4471";
const CURSEFORGE_SHADER_CLASS: &str = "6552";
/// 每次最多展示的版本数量
const MAX_VERSIONS: usize = 30;
/// 下载模组时自动补齐的必需依赖数量上限
const MAX_AUTO_DEPS: usize = 32;
/// 项目详情与版本缓存条目上限（按最近使用淘汰，避免长会话内存无限增长）
const MAX_CACHE_ENTRIES: usize = 64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const USER_AGENT: &str = concat!(
    "CEMCL/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/a2559fb/CEMCL)"
);

/// 有界 LRU 缓存，容量上限较小时用访问序数淘汰最久未用项
struct BoundedCache<K, V> {
    entries: HashMap<K, (u64, V)>,
    tick: u64,
    max_entries: usize,
}

impl<K: Eq + Hash + Clone, V> BoundedCache<K, V> {
    fn new(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            tick: 0,
            max_entries: max_entries.max(1),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        let tick = self.next_tick();
        if let Some((last_used, value)) = self.entries.get_mut(key) {
            *last_used = tick;
            Some(value)
        } else {
            None
        }
    }

    fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(_, value)| value)
    }

    fn insert(&mut self, key: K, value: V) {
        let tick = self.next_tick();
        self.entries.insert(key, (tick, value));
        if self.entries.len() > self.max_entries {
            if let Some(evict) = self
                .entries
                .iter()
                .min_by_key(|(_, (last_used, _))| *last_used)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&evict);
            }
        }
    }
}

/// 资源必需前置依赖引用
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDep {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
}

/// 版本下的一个可下载文件
#[derive(Clone)]
struct ResourceFile {
    id: String,
    project_id: String,
    name: String,
    game_versions: String,
    filename: String,
    url: String,
    sha1: Option<String>,
    size: Option<u64>,
    dependencies: Vec<ResourceDep>,
}

type CacheKey = (ResourceSource, ResourceKind, String);

/// 所选实例的下载目录与版本过滤信息
pub struct InstanceInfo {
    /// 原版 MC 版本（沿 `inheritsFrom` 找到的原版 id）
    pub mc_version: Option<String>,
    /// `fabric` / `forge` / `neoforge` / `quilt`，原版为 None
    pub loader: Option<String>,
    /// 该实例实际使用的游戏目录（版本隔离时是 `versions/<id>`）
    pub game_dir: PathBuf,
}

// --- 最小化 API 响应反序列化模型（跳过正文外的大字段，避免 Value DOM 内存膨胀） ---

#[derive(Deserialize)]
struct ModrinthSearchResponse {
    hits: Vec<ModrinthSearchHit>,
}

#[derive(Deserialize)]
struct ModrinthSearchHit {
    project_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    downloads: u64,
}

#[derive(Deserialize)]
struct CurseForgeSearchResponse {
    data: Vec<CurseForgeModSummary>,
}

#[derive(Deserialize)]
struct CurseForgeAuthor {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct CurseForgeModSummary {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    authors: Vec<CurseForgeAuthor>,
    #[serde(rename = "downloadCount", default)]
    download_count: u64,
}

#[derive(Deserialize, Default)]
struct ModrinthLicense {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct ModrinthProjectDetails {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    updated: String,
    #[serde(default)]
    license: ModrinthLicense,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    project_type: String,
}

#[derive(Deserialize)]
struct CurseForgeDetailsWrapper {
    data: CurseForgeProjectDetails,
}

#[derive(Deserialize)]
struct CurseForgeCategory {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize, Default)]
struct CurseForgeLinks {
    #[serde(rename = "websiteUrl", default)]
    website_url: String,
}

#[derive(Deserialize)]
struct CurseForgeProjectDetails {
    #[serde(default)]
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    categories: Vec<CurseForgeCategory>,
    #[serde(rename = "downloadCount", default)]
    download_count: u64,
    #[serde(rename = "dateModified", default)]
    date_modified: String,
    #[serde(default)]
    links: CurseForgeLinks,
}

#[derive(Deserialize, Default)]
struct ModrinthFileHashes {
    #[serde(default)]
    sha1: Option<String>,
}

#[derive(Deserialize)]
struct ModrinthVersionFile {
    filename: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    hashes: ModrinthFileHashes,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Deserialize)]
struct ModrinthDependency {
    #[serde(default)]
    dependency_type: String,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    version_id: Option<String>,
}

#[derive(Deserialize)]
struct ModrinthVersionItem {
    id: String,
    project_id: String,
    #[serde(default)]
    version_number: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    files: Vec<ModrinthVersionFile>,
    #[serde(default)]
    dependencies: Vec<ModrinthDependency>,
}

#[derive(Deserialize)]
struct CurseForgeFilesResponse {
    data: Vec<CurseForgeFileItem>,
}

#[derive(Deserialize)]
struct CurseForgeHash {
    #[serde(default)]
    algo: u64,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct CurseForgeDependency {
    #[serde(rename = "modId")]
    mod_id: u64,
    #[serde(rename = "relationType")]
    relation_type: u64,
}

#[derive(Deserialize)]
struct CurseForgeFileItem {
    id: u64,
    #[serde(default, rename = "modId")]
    mod_id: Option<u64>,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "displayName", default)]
    display_name: Option<String>,
    #[serde(rename = "downloadUrl", default)]
    download_url: Option<String>,
    #[serde(rename = "gameVersions", default)]
    game_versions: Vec<String>,
    #[serde(default)]
    hashes: Vec<CurseForgeHash>,
    #[serde(rename = "fileLength", default)]
    file_length: Option<u64>,
    #[serde(default)]
    dependencies: Vec<CurseForgeDependency>,
}

#[derive(Deserialize)]
struct ProfileInheritMeta {
    #[serde(default)]
    id: Option<String>,
    #[serde(rename = "inheritsFrom", default)]
    inherits_from: Option<String>,
}

enum RawVersion {
    Modrinth(ModrinthVersionItem),
    CurseForge(CurseForgeFileItem),
}

pub struct ResourceManager {
    /// 按 (来源, 类型, 项目 id) 缓存版本列表，下载时按版本 id 取文件
    files: BoundedCache<CacheKey, Vec<ResourceFile>>,
    /// 按 (来源, 类型, 项目 id) 缓存项目详情
    details: BoundedCache<CacheKey, ResourceDetails>,
    modrinth_api: String,
    mcim_api: String,
    ui: UiSender,
}

impl ResourceManager {
    pub fn new(ui: UiSender) -> Result<Self, LauncherError> {
        Ok(Self {
            files: BoundedCache::new(MAX_CACHE_ENTRIES),
            details: BoundedCache::new(MAX_CACHE_ENTRIES),
            modrinth_api: MODRINTH_API.to_owned(),
            mcim_api: MCIM_API.to_owned(),
            ui,
        })
    }

    pub fn new_with_endpoints(
        ui: tokio::sync::mpsc::UnboundedSender<UIUpdate>,
        modrinth_api: String,
        mcim_api: String,
    ) -> Self {
        Self {
            files: BoundedCache::new(MAX_CACHE_ENTRIES),
            details: BoundedCache::new(MAX_CACHE_ENTRIES),
            modrinth_api,
            mcim_api,
            ui: UiSender::new(ui),
        }
    }

    fn modrinth_base(&self, source: ResourceSource) -> String {
        match source {
            ResourceSource::ModrinthMirror => format!("{}/modrinth/v2", self.mcim_api),
            _ => self.modrinth_api.clone(),
        }
    }

    /// 搜索项目并更新 Resources 页
    pub async fn search(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        query: &str,
        filter: Option<&InstanceInfo>,
    ) -> Result<(), LauncherError> {
        let projects = match source {
            ResourceSource::Modrinth | ResourceSource::ModrinthMirror => {
                self.search_modrinth(source, kind, query, filter).await?
            }
            ResourceSource::CurseForge => self.search_curseforge(kind, query, filter).await?,
        };
        self.ui
            .send(UIUpdate::SetResourceList(source, kind, projects))
    }

    /// 获取项目详情与版本（版本按实例的 MC 版本与 mod loader 过滤）
    pub async fn select(
        &mut self,
        source: ResourceSource,
        kind: ResourceKind,
        project: &str,
        candidates: &[(i32, InstanceInfo)],
    ) -> Result<(), LauncherError> {
        let key = (source, kind, project.to_string());
        // 详情获取失败不应阻塞版本列表与下载
        let details = match self.details.get(&key) {
            Some(details) => Some(details.clone()),
            None => match self.fetch_details(source, project).await {
                Ok(details) => {
                    self.details.insert(key.clone(), details.clone());
                    Some(details)
                }
                Err(e) => {
                    log::warn!("failed to fetch resource details: {e}");
                    None
                }
            },
        };

        if let Some(details) = details {
            self.ui.send(UIUpdate::SetResourceDetails(
                project.to_string(),
                Box::new(details),
            ))?;
        }
        let (instance, files) = self.versions(source, kind, project, candidates).await?;
        let list = files.iter().map(i_resource_version).collect();
        self.files.insert(key, files);
        self.ui.send(UIUpdate::SetResourceVersions(
            project.to_string(),
            instance,
            list,
        ))
    }

    async fn fetch_details(
        &self,
        source: ResourceSource,
        project: &str,
    ) -> Result<ResourceDetails, LauncherError> {
        match source {
            ResourceSource::Modrinth | ResourceSource::ModrinthMirror => {
                let data: ModrinthProjectDetails = self
                    .get_json(
                        &format!("{}/project/{project}", self.modrinth_base(source)),
                        &[],
                    )
                    .await?;
                Ok(i_modrinth_details(data))
            }
            ResourceSource::CurseForge => {
                let wrapper: CurseForgeDetailsWrapper = self
                    .get_json(
                        &format!("{}/curseforge/v1/mods/{project}", self.mcim_api),
                        &[],
                    )
                    .await?;
                Ok(i_curseforge_details(wrapper.data))
            }
        }
    }

    /// 递归解析模组下载阶段缺失的必需前置依赖（按项目与版本去重并限制总数，避免环路与失效元数据阻塞主下载）。
    async fn resolve_mod_dependencies(
        &self,
        source: ResourceSource,
        root_project: &str,
        root: &ResourceFile,
        instance: &InstanceInfo,
    ) -> Vec<ResourceFile> {
        if root.dependencies.is_empty() {
            return Vec::new();
        }
        let mut known_names: HashSet<String> = crate::mods::list(&instance.game_dir)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| {
                name.strip_suffix(".disabled")
                    .unwrap_or(&name)
                    .to_ascii_lowercase()
            })
            .collect();
        known_names.insert(root.filename.to_ascii_lowercase());

        let mut visited_projects = HashSet::new();
        let mut visited_versions = HashSet::new();
        visited_projects.insert(root_project.to_owned());
        visited_versions.insert(root.id.clone());

        let candidate = vec![(
            0,
            InstanceInfo {
                mc_version: instance.mc_version.clone(),
                loader: instance.loader.clone(),
                game_dir: instance.game_dir.clone(),
            },
        )];
        let mut queue: VecDeque<ResourceDep> = root.dependencies.iter().cloned().collect();
        let mut resolved = Vec::new();

        while let Some(dep) = queue.pop_front() {
            if resolved.len() >= MAX_AUTO_DEPS {
                log::warn!("Reached automatic dependency limit ({MAX_AUTO_DEPS})");
                break;
            }
            if dep
                .project_id
                .as_deref()
                .is_some_and(|id| visited_projects.contains(id))
                || dep
                    .version_id
                    .as_deref()
                    .is_some_and(|id| visited_versions.contains(id))
            {
                continue;
            }
            let fetched = match source {
                ResourceSource::Modrinth | ResourceSource::ModrinthMirror => {
                    let base = self.modrinth_base(source);
                    if let Some(vid) = dep.version_id.as_deref() {
                        if !valid_modrinth_id(vid) {
                            continue;
                        }
                        visited_versions.insert(vid.to_owned());
                        match self
                            .get_json::<ModrinthVersionItem>(&format!("{base}/version/{vid}"), &[])
                            .await
                        {
                            Ok(item) if modrinth_version_compatible(&item, instance) => {
                                i_modrinth_file_at(source, &item, &self.mcim_api)
                            }
                            Ok(_) => {
                                log::warn!("Skipping incompatible required Modrinth version {vid}");
                                None
                            }
                            Err(e) => {
                                log::warn!("Failed to fetch required Modrinth version {vid}: {e}");
                                None
                            }
                        }
                    } else if let Some(pid) = dep.project_id.as_deref() {
                        if !valid_modrinth_id(pid) {
                            continue;
                        }
                        visited_projects.insert(pid.to_owned());
                        let mut params = Vec::new();
                        if let Some(mc) = instance.mc_version.as_deref() {
                            params.push(("game_versions", serde_json::json!([mc]).to_string()));
                        }
                        if let Some(loader) = instance.loader.as_deref() {
                            params.push(("loaders", serde_json::json!([loader]).to_string()));
                        }
                        match self
                            .get_json::<Vec<ModrinthVersionItem>>(
                                &format!("{base}/project/{pid}/version"),
                                &params,
                            )
                            .await
                        {
                            Ok(items) => {
                                let raw: Vec<_> =
                                    items.into_iter().map(RawVersion::Modrinth).collect();
                                select_files_at(
                                    source,
                                    ResourceKind::Mod,
                                    &raw,
                                    &candidate,
                                    &self.mcim_api,
                                )
                                .1
                                .into_iter()
                                .next()
                            }
                            Err(e) => {
                                log::warn!("Failed to fetch required Modrinth project {pid}: {e}");
                                None
                            }
                        }
                    } else {
                        None
                    }
                }
                ResourceSource::CurseForge => {
                    let Some(pid) = dep.project_id.as_deref() else {
                        continue;
                    };
                    if !valid_curseforge_id(pid) {
                        continue;
                    }
                    visited_projects.insert(pid.to_owned());
                    match self
                        .get_json::<CurseForgeFilesResponse>(
                            &format!("{}/curseforge/v1/mods/{pid}/files", self.mcim_api),
                            &[],
                        )
                        .await
                    {
                        Ok(res) => {
                            let raw: Vec<_> =
                                res.data.into_iter().map(RawVersion::CurseForge).collect();
                            select_files_at(
                                source,
                                ResourceKind::Mod,
                                &raw,
                                &candidate,
                                &self.mcim_api,
                            )
                            .1
                            .into_iter()
                            .next()
                        }
                        Err(e) => {
                            log::warn!("Failed to fetch required CurseForge project {pid}: {e}");
                            None
                        }
                    }
                }
            };
            let Some(file) = fetched else {
                continue;
            };
            if !file.project_id.is_empty() {
                visited_projects.insert(file.project_id.clone());
            }
            visited_versions.insert(file.id.clone());
            // 即使本地已有同名 jar，仍继续展开其前置依赖以补齐传递缺失项。
            queue.extend(file.dependencies.iter().cloned());
            let valid_jar = Path::new(&file.filename)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == file.filename && n.to_ascii_lowercase().ends_with(".jar"));
            if !valid_jar {
                log::warn!(
                    "Skipping dependency with unsafe filename: {}",
                    file.filename
                );
                continue;
            }
            let norm = file.filename.to_ascii_lowercase();
            if known_names.insert(norm) {
                resolved.push(file);
            }
        }
        resolved
    }

    /// 构造主资源与自动补齐前置依赖的下载任务列表（不启动任务集）。
    #[allow(clippy::too_many_arguments)]
    pub async fn prepare_download_tasks(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        project: &str,
        version: &str,
        installation: Option<&MCInstallation>,
        game_path: &Path,
        downloader: &downloader::DownloadManager,
    ) -> Result<(String, PathBuf, Vec<TaskInfo>), LauncherError> {
        let key = (source, kind, project.to_string());
        let file = self
            .files
            .peek(&key)
            .and_then(|files| files.iter().find(|f| f.id == version))
            .ok_or_else(|| {
                LauncherError::ClientError(format!(
                    "version {version} of {project} is not in the cached list"
                ))
            })?
            .clone();

        let (dir, taskset_id, instance_opt) = match kind {
            ResourceKind::Modpack => (
                game_path.join("modpacks"),
                format!("modpack-{project}-{version}"),
                None,
            ),
            ResourceKind::Mod | ResourceKind::Shader => {
                let installation = installation.ok_or(LauncherError::OutOfRange)?;
                let instance = instance_info(installation, game_path);
                let subdir = match kind {
                    ResourceKind::Mod => "mods",
                    ResourceKind::Shader => "shaderpacks",
                    ResourceKind::Modpack => unreachable!(),
                };
                (
                    instance.game_dir.join(subdir),
                    format!("resource-{}-{project}-{version}", installation.key()),
                    Some(instance),
                )
            }
        };

        let filename = Path::new(&file.filename)
            .file_name()
            .ok_or(LauncherError::FileNotFound)?;
        let save_path = dir.join(filename);
        if downloader.writes_under(&save_path) {
            return Err(LauncherError::FileBusy);
        }
        if kind == ResourceKind::Mod {
            if dir.is_symlink() || save_path.is_symlink() {
                return Err(LauncherError::Mod(
                    "Unexpected symlink in mods directory".into(),
                ));
            }
            let mut disabled = save_path.clone().into_os_string();
            disabled.push(".disabled");
            if Path::new(&disabled).try_exists()? {
                return Err(LauncherError::FileAlreadyExists);
            }
        }
        create_dir_all(&dir)?;

        let mut tasks = Vec::new();
        let mut primary = TaskInfo::new(
            file.url.clone(),
            save_path.clone(),
            file.sha1.clone(),
            None,
            None,
            None,
            None,
            None,
        );
        primary.expected_size = file.size;
        tasks.push(primary);

        if kind == ResourceKind::Mod
            && let Some(instance) = instance_opt.as_ref()
        {
            for dep in self
                .resolve_mod_dependencies(source, project, &file, instance)
                .await
            {
                let Some(dep_name) = Path::new(&dep.filename).file_name() else {
                    continue;
                };
                let dep_path = dir.join(dep_name);
                if downloader.writes_under(&dep_path) || dep_path.is_symlink() {
                    log::warn!("Skipping dependency conflict: {}", dep.filename);
                    continue;
                }
                let mut disabled = dep_path.clone().into_os_string();
                disabled.push(".disabled");
                if dep_path.try_exists().unwrap_or(false)
                    || Path::new(&disabled).try_exists().unwrap_or(false)
                {
                    log::warn!("Skipping already present dependency: {}", dep.filename);
                    continue;
                }
                let mut task =
                    TaskInfo::new(dep.url, dep_path, dep.sha1, None, None, None, None, None);
                task.expected_size = dep.size;
                tasks.push(task);
            }
        }

        Ok((taskset_id, save_path, tasks))
    }

    /// 将选中的版本（及模组缺失的必需前置依赖）加入下载队列，返回任务集 id 与主文件保存路径。
    #[allow(clippy::too_many_arguments)]
    pub async fn download(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        project: &str,
        version: &str,
        installation: Option<&MCInstallation>,
        game_path: &Path,
        tasks: &TaskManager,
    ) -> Result<(String, PathBuf), LauncherError> {
        let (id, save_path, task_list) = self
            .prepare_download_tasks(
                source,
                kind,
                project,
                version,
                installation,
                game_path,
                tasks.downloader(),
            )
            .await?;
        tasks.downloader().add_taskset(id.clone(), task_list);
        tasks.downloader().start_taskset(id.clone())?;
        Ok((id, save_path))
    }

    async fn search_modrinth(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        query: &str,
        filter: Option<&InstanceInfo>,
    ) -> Result<Vec<ResourceProject>, LauncherError> {
        let project_type = match kind {
            ResourceKind::Mod => "mod",
            ResourceKind::Modpack => "modpack",
            ResourceKind::Shader => "shader",
        };
        let mut facets = vec![vec![format!("project_type:{project_type}")]];
        if let Some(info) = filter {
            if let Some(version) = &info.mc_version {
                facets.push(vec![format!("versions:{version}")]);
            }
            if kind == ResourceKind::Mod {
                if let Some(loader) = &info.loader {
                    facets.push(vec![format!("categories:{loader}")]);
                }
            }
        }
        let facets = serde_json::json!(facets).to_string();
        let response: ModrinthSearchResponse = self
            .get_json(
                &format!("{}/search", self.modrinth_base(source)),
                &[
                    ("query", query.to_string()),
                    ("limit", "20".to_string()),
                    ("index", "relevance".to_string()),
                    ("facets", facets),
                ],
            )
            .await?;

        Ok(response
            .hits
            .into_iter()
            .map(|hit| ResourceProject {
                id: hit.project_id,
                name: hit.title,
                description: hit.description,
                author: hit.author,
                downloads: format_downloads(hit.downloads),
            })
            .collect())
    }

    async fn search_curseforge(
        &self,
        kind: ResourceKind,
        query: &str,
        filter: Option<&InstanceInfo>,
    ) -> Result<Vec<ResourceProject>, LauncherError> {
        let mut params = vec![
            ("gameId", CURSEFORGE_GAME_ID.to_string()),
            (
                "classId",
                match kind {
                    ResourceKind::Mod => CURSEFORGE_MOD_CLASS,
                    ResourceKind::Modpack => CURSEFORGE_MODPACK_CLASS,
                    ResourceKind::Shader => CURSEFORGE_SHADER_CLASS,
                }
                .to_string(),
            ),
            ("pageSize", "20".to_string()),
            ("sortField", "6".to_string()),
            ("sortOrder", "desc".to_string()),
        ];
        if let Some(version) = filter.and_then(|info| info.mc_version.as_ref()) {
            params.push(("gameVersion", version.clone()));
        }
        if !query.is_empty() {
            params.push(("searchFilter", query.to_string()));
        }
        let response: CurseForgeSearchResponse = self
            .get_json(
                &format!("{}/curseforge/v1/mods/search", self.mcim_api),
                &params,
            )
            .await?;

        Ok(response
            .data
            .into_iter()
            .map(|node| ResourceProject {
                id: node.id.to_string(),
                name: node.name,
                description: node.summary,
                author: node
                    .authors
                    .into_iter()
                    .next()
                    .map(|a| a.name)
                    .unwrap_or_default(),
                downloads: format_downloads(node.download_count),
            })
            .collect())
    }

    async fn versions(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        project: &str,
        candidates: &[(i32, InstanceInfo)],
    ) -> Result<(i32, Vec<ResourceFile>), LauncherError> {
        // 一次请求覆盖候选实例，在截断文件列表之前匹配版本与加载器。
        let versions: Vec<RawVersion> = match source {
            ResourceSource::CurseForge => {
                // MCIM 的文件接口带查询参数时会返回 502。
                let res: CurseForgeFilesResponse = self
                    .get_json(
                        &format!("{}/curseforge/v1/mods/{project}/files", self.mcim_api),
                        &[],
                    )
                    .await?;
                res.data.into_iter().map(RawVersion::CurseForge).collect()
            }
            _ => {
                let mut params = Vec::new();
                let versions: Vec<_> = candidates
                    .iter()
                    .filter_map(|(_, i)| i.mc_version.as_deref())
                    .collect();
                if !versions.is_empty() && versions.len() == candidates.len() {
                    params.push(("game_versions", serde_json::json!(versions).to_string()));
                }
                let res: Vec<ModrinthVersionItem> = self
                    .get_json(
                        &format!("{}/project/{project}/version", self.modrinth_base(source)),
                        &params,
                    )
                    .await?;
                res.into_iter().map(RawVersion::Modrinth).collect()
            }
        };
        Ok(select_files_at(
            source,
            kind,
            &versions,
            candidates,
            &self.mcim_api,
        ))
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        url: &str,
        params: &[(&str, String)],
    ) -> Result<T, LauncherError> {
        let client = if url.starts_with("http://127.0.0.1") {
            reqwest::Client::builder().no_proxy().build()?
        } else {
            http_client()
        };
        let mut request = client
            .get(url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(REQUEST_TIMEOUT);
        if !params.is_empty() {
            request = request.query(params);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            // 远端正文可能含凭据或请求参数；只展示稳定的 HTTP 状态。
            return Err(LauncherError::ClientError(status.to_string()));
        }
        Ok(response.json().await?)
    }
}

fn valid_modrinth_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn valid_curseforge_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn modrinth_version_compatible(item: &ModrinthVersionItem, instance: &InstanceInfo) -> bool {
    if let Some(mc) = instance.mc_version.as_deref()
        && !item.game_versions.iter().any(|v| v == mc)
    {
        return false;
    }
    if let Some(loader) = instance.loader.as_deref()
        && !item.loaders.iter().any(|v| v == loader)
    {
        return false;
    }
    true
}

fn i_modrinth_details(data: ModrinthProjectDetails) -> ResourceDetails {
    let url = if data.slug.is_empty() || data.project_type.is_empty() {
        String::new()
    } else {
        format!("https://modrinth.com/{}/{}", data.project_type, data.slug)
    };
    ResourceDetails {
        name: data.title,
        summary: data.description,
        description: plain_markdown(&data.body),
        categories: data.categories.join(", "),
        loaders: data.loaders.join(", "),
        downloads: format_downloads(data.downloads),
        updated: i_date_str(&data.updated),
        license: data.license.name.or(data.license.id).unwrap_or_default(),
        url,
    }
}

fn i_curseforge_details(data: CurseForgeProjectDetails) -> ResourceDetails {
    let categories = data
        .categories
        .iter()
        .map(|c| c.name.as_str())
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    ResourceDetails {
        name: data.name,
        summary: data.summary,
        description: String::new(),
        categories,
        loaders: String::new(),
        downloads: format_downloads(data.download_count),
        updated: i_date_str(&data.date_modified),
        license: String::new(),
        url: data.links.website_url,
    }
}

/// 解析 Modrinth 项目详情（`/project/{id}`）
pub fn parse_modrinth_details(node: &Value) -> ResourceDetails {
    match serde_json::from_value::<ModrinthProjectDetails>(node.clone()) {
        Ok(data) => i_modrinth_details(data),
        Err(_) => ResourceDetails::default(),
    }
}

/// 解析 CurseForge 项目详情（`/mods/{id}` 的 `data` 字段）
pub fn parse_curseforge_details(data: &Value) -> ResourceDetails {
    match serde_json::from_value::<CurseForgeProjectDetails>(data.clone()) {
        Ok(data) => i_curseforge_details(data),
        Err(_) => ResourceDetails::default(),
    }
}

/// ISO 时间取日期部分
fn i_date_str(text: &str) -> String {
    if text.len() >= 10 && text.as_bytes().get(4) == Some(&b'-') {
        text[..10].to_string()
    } else {
        text.to_string()
    }
}

/// 粗略清理 Markdown，供右侧纯文本介绍使用
fn plain_markdown(input: &str) -> String {
    let mut out = String::new();
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '!' if chars.peek() == Some(&'[') => {
                chars.next();
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                }
                i_skip_link_target(&mut chars);
            }
            '[' => {
                let mut text = String::new();
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                    text.push(c);
                }
                i_skip_link_target(&mut chars);
                out.push_str(&text);
            }
            '<' => {
                for c in chars.by_ref() {
                    if c == '>' {
                        break;
                    }
                }
            }
            '#' | '*' | '_' | '`' | '\r' => {}
            '\n' => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            _ => out.push(c),
        }
    }
    let mut result = String::new();
    for line in out.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            if !result.is_empty() && !result.ends_with("\n\n") {
                result.push('\n');
            }
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }
    result.trim().chars().take(3000).collect()
}

/// 跳过 Markdown 链接的 `(target)` 部分
fn i_skip_link_target(chars: &mut std::iter::Peekable<std::str::Chars>) {
    if chars.next() != Some('(') {
        return;
    }
    let mut depth = 0usize;
    for c in chars.by_ref() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => break,
            ')' => depth -= 1,
            _ => {}
        }
    }
}

fn i_modrinth_file_at(
    source: ResourceSource,
    version: &ModrinthVersionItem,
    mcim_api: &str,
) -> Option<ResourceFile> {
    let file = version
        .files
        .iter()
        .find(|file| file.primary)
        .or_else(|| version.files.first())?;
    let url = if source == ResourceSource::ModrinthMirror {
        format!(
            "{mcim_api}/data/{}/versions/{}/{}",
            version.project_id,
            version.id,
            encode_path_segment(&file.filename)
        )
    } else {
        if file.url.is_empty() {
            return None;
        }
        file.url.clone()
    };
    let dependencies = version
        .dependencies
        .iter()
        .filter(|dep| dep.dependency_type == "required")
        .map(|dep| ResourceDep {
            project_id: dep.project_id.clone(),
            version_id: dep.version_id.clone(),
        })
        .collect();
    Some(ResourceFile {
        id: version.id.clone(),
        project_id: version.project_id.clone(),
        name: version
            .version_number
            .as_deref()
            .or(version.name.as_deref())
            .unwrap_or_default()
            .to_string(),
        game_versions: i_join_game_versions(&version.game_versions),
        filename: file.filename.clone(),
        url,
        sha1: file.hashes.sha1.clone(),
        size: file.size,
        dependencies,
    })
}

// Retained for pre-existing inline tests below.
#[allow(dead_code)]
fn select_files(
    source: ResourceSource,
    kind: ResourceKind,
    versions: &[RawVersion],
    candidates: &[(i32, InstanceInfo)],
) -> (i32, Vec<ResourceFile>) {
    select_files_at(source, kind, versions, candidates, MCIM_API)
}

fn select_files_at(
    source: ResourceSource,
    kind: ResourceKind,
    versions: &[RawVersion],
    candidates: &[(i32, InstanceInfo)],
    mcim_api: &str,
) -> (i32, Vec<ResourceFile>) {
    let files_for = |info: Option<&InstanceInfo>| {
        versions
            .iter()
            .filter_map(|item| {
                let (games, loaders, is_curseforge) = match item {
                    RawVersion::Modrinth(v) => (&v.game_versions, Some(&v.loaders), false),
                    RawVersion::CurseForge(f) => (&f.game_versions, None, true),
                };
                if let Some(version) = info.and_then(|i| i.mc_version.as_deref()) {
                    if !games.iter().any(|v| v == version) {
                        return None;
                    }
                }
                if kind == ResourceKind::Mod {
                    if let Some(loader) = info.and_then(|i| i.loader.as_deref()) {
                        let matches = if is_curseforge {
                            let display = i_loader_display(loader);
                            games.iter().any(|v| v == display)
                        } else {
                            loaders.is_some_and(|list| list.iter().any(|v| v == loader))
                        };
                        if !matches {
                            return None;
                        }
                    }
                }
                match item {
                    RawVersion::Modrinth(v) => i_modrinth_file_at(source, v, mcim_api),
                    RawVersion::CurseForge(f) => i_curseforge_file_at(f, mcim_api),
                }
            })
            .take(MAX_VERSIONS)
            .collect::<Vec<_>>()
    };
    let Some((first, _)) = candidates.first() else {
        return (-1, files_for(None));
    };
    // 原版实例没有加载器约束。优先匹配已知加载器，再允许按 MC 版本浏览。
    let mut fallback = None;
    for (index, info) in candidates {
        let version_only = kind == ResourceKind::Mod && info.loader.is_none();
        if version_only && fallback.is_some() {
            continue;
        }
        let files = files_for(Some(info));
        if !files.is_empty() {
            if version_only {
                fallback = Some((*index, files));
            } else {
                return (*index, files);
            }
        }
    }
    fallback.unwrap_or((*first, Vec::new()))
}

fn i_curseforge_file_at(file: &CurseForgeFileItem, mcim_api: &str) -> Option<ResourceFile> {
    let id = file.id;
    let url = match file.download_url.as_deref().filter(|url| !url.is_empty()) {
        Some(url) => url.to_string(),
        // 作者禁止第三方分发时官方接口不给 downloadUrl，改用 MCIM 文件 CDN
        None => format!(
            "{mcim_api}/files/{}/{}/{}",
            id / 1000,
            id % 1000,
            encode_path_segment(&file.file_name)
        ),
    };
    let dependencies = file
        .dependencies
        .iter()
        .filter(|dep| dep.relation_type == 3)
        .map(|dep| ResourceDep {
            project_id: Some(dep.mod_id.to_string()),
            version_id: None,
        })
        .collect();
    Some(ResourceFile {
        id: id.to_string(),
        project_id: file.mod_id.map(|m| m.to_string()).unwrap_or_default(),
        name: file
            .display_name
            .as_deref()
            .unwrap_or(&file.file_name)
            .to_string(),
        game_versions: i_join_game_versions(&file.game_versions),
        filename: file.file_name.clone(),
        url,
        sha1: file
            .hashes
            .iter()
            .find(|hash| hash.algo == 1 && !hash.value.is_empty())
            .map(|hash| hash.value.clone()),
        size: file.file_length,
        dependencies,
    })
}

fn i_join_game_versions(versions: &[String]) -> String {
    let mut result = Vec::new();
    for version in versions {
        // CurseForge 的 gameVersions 混有 Client/Server/loader 名称，只展示版本号
        if version.starts_with(|c: char| c.is_ascii_digit()) {
            result.push(version.as_str());
            if result.len() == 3 {
                break;
            }
        }
    }
    result.join(", ")
}

fn i_resource_version(file: &ResourceFile) -> ResourceVersion {
    ResourceVersion {
        id: file.id.clone(),
        name: file.name.clone(),
        game_versions: file.game_versions.clone(),
        filename: file.filename.clone(),
        size: file
            .size
            .map(format_size)
            .unwrap_or_else(|| String::from("?")),
    }
}

/// 所选实例的游戏目录与用于过滤的版本信息
pub fn instance_info(installation: &MCInstallation, game_path: &Path) -> InstanceInfo {
    let profile = installation.profile();
    let version_dir = game_path.join("versions").join(profile);
    let mut mc_version = looks_like_mc_version(profile).then(|| profile.to_owned());
    let mut loader = loader_from_id(profile).map(str::to_string);
    let mut path = version_dir.join(format!("{profile}.json"));

    // profile JSON 通过 inheritsFrom 指向原版；沿链找到原版 id（仅解析 id 与 inheritsFrom 字段）
    for depth in 0..8 {
        let Ok(file) = File::open(&path) else {
            break;
        };
        let Ok(meta) = serde_json::from_reader::<_, ProfileInheritMeta>(BufReader::new(file))
        else {
            break;
        };
        if let Some(id) = meta.id.as_deref() {
            if depth == 0 {
                loader = loader_from_id(id).map(str::to_string);
            }
            if looks_like_mc_version(id) {
                mc_version = Some(id.to_string());
            }
        }
        let Some(parent) = meta.inherits_from else {
            break;
        };
        if looks_like_mc_version(&parent) {
            mc_version = Some(parent.clone());
        }
        let Some(versions_dir) = path.parent().and_then(Path::parent) else {
            break;
        };
        path = versions_dir.join(&parent).join(format!("{parent}.json"));
    }

    InstanceInfo {
        mc_version,
        loader,
        game_dir: installation.game_dir(game_path),
    }
}

/// 从版本 profile 的 id 判断 mod loader
pub fn loader_from_id(id: &str) -> Option<&'static str> {
    let id = id.to_ascii_lowercase();
    if id.contains("neoforge") {
        Some("neoforge")
    } else if id.contains("quilt") {
        Some("quilt")
    } else if id.contains("fabric") {
        Some("fabric")
    } else if id.contains("forge") {
        Some("forge")
    } else {
        None
    }
}

/// 原版版本号只由数字与点组成（快照版本不参与过滤）
pub fn looks_like_mc_version(id: &str) -> bool {
    id.contains('.')
        && id
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

fn i_loader_display(loader: &str) -> &'static str {
    match loader {
        "fabric" => "Fabric",
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        "quilt" => "Quilt",
        _ => "",
    }
}

/// 下载量缩写
pub fn format_downloads(downloads: u64) -> String {
    match downloads {
        n if n >= 1_000_000_000 => format!("{:.1}B", n as f64 / 1_000_000_000.0),
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1_000_000.0),
        n if n >= 1_000 => format!("{:.1}K", n as f64 / 1_000.0),
        n => n.to_string(),
    }
}

/// 文件大小（二进制单位）
pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes < KIB {
        format!("{bytes:.0} B")
    } else if bytes < KIB * KIB {
        format!("{:.1} KiB", bytes / KIB)
    } else if bytes < KIB * KIB * KIB {
        format!("{:.1} MiB", bytes / (KIB * KIB))
    } else {
        format!("{:.2} GiB", bytes / (KIB * KIB * KIB))
    }
}

/// 百分号编码 URL 路径段（保留 RFC 3986 unreserved 字符）
pub fn encode_path_segment(segment: &str) -> String {
    let mut result = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            result.push(byte as char);
        } else {
            result.push('%');
            result.push_str(&format!("{byte:02X}"));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn instance(version: &str, loader: &str) -> InstanceInfo {
        InstanceInfo {
            mc_version: Some(version.into()),
            loader: Some(loader.into()),
            game_dir: PathBuf::new(),
        }
    }

    #[test]
    fn modrinth_selects_first_compatible_instance_before_limiting_files() {
        let mut versions: Vec<RawVersion> = (0..MAX_VERSIONS)
            .map(|_| {
                RawVersion::Modrinth(
                    serde_json::from_value(json!({
                        "id":"old", "project_id":"p", "game_versions":["1.19"], "loaders":["fabric"],
                        "files":[{"filename":"old.jar","url":"old"}]
                    }))
                    .unwrap(),
                )
            })
            .collect();
        versions.push(RawVersion::Modrinth(
            serde_json::from_value(json!({
                "id":"new", "project_id":"p", "game_versions":["1.21"], "loaders":["fabric"],
                "files":[{"filename":"new.jar","url":"new"}]
            }))
            .unwrap(),
        ));
        let candidates = [
            (2, instance("1.21", "forge")),
            (1, instance("1.21", "fabric")),
            (0, instance("1.19", "fabric")),
        ];
        for source in [ResourceSource::Modrinth, ResourceSource::ModrinthMirror] {
            let (selected, files) = select_files(source, ResourceKind::Mod, &versions, &candidates);
            assert_eq!(selected, 1);
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].id, "new");
            let (selected, files) =
                select_files(source, ResourceKind::Mod, &versions, &candidates[..1]);
            assert_eq!(selected, 2);
            assert!(files.is_empty());
        }
    }

    #[test]
    fn mod_prefers_matching_loader_over_vanilla_for_the_same_game_version() {
        let files = [RawVersion::CurseForge(
            serde_json::from_value(
                json!({"id":1234,"fileName":"test.jar","gameVersions":["1.21","Fabric"]}),
            )
            .unwrap(),
        )];
        let mut vanilla = instance("1.21", "fabric");
        vanilla.loader = None;
        let candidates = [(0, vanilla), (1, instance("1.21", "fabric"))];
        let select = |instances: &[(i32, InstanceInfo)]| {
            select_files(
                ResourceSource::CurseForge,
                ResourceKind::Mod,
                &files,
                instances,
            )
            .0
        };
        assert_eq!(select(&candidates), 1);
        assert_eq!(select(&candidates[..1]), 0);
    }

    #[test]
    fn curseforge_matches_loader_only_for_mods_and_allows_browsing_without_instances() {
        let files = [RawVersion::CurseForge(
            serde_json::from_value(
                json!({"id":1234,"fileName":"test.jar","gameVersions":["1.21","NeoForge"]}),
            )
            .unwrap(),
        )];
        let candidates = [
            (0, instance("1.20", "neoforge")),
            (1, instance("1.21", "forge")),
            (2, instance("1.21", "neoforge")),
        ];
        let source = ResourceSource::CurseForge;
        assert_eq!(
            select_files(source, ResourceKind::Mod, &files, &candidates).0,
            2
        );
        assert_eq!(
            select_files(source, ResourceKind::Shader, &files, &candidates).0,
            1
        );
        let (selected, list) = select_files(source, ResourceKind::Mod, &files, &[]);
        assert_eq!(selected, -1);
        assert_eq!(list.len(), 1);
    }
}
