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
use reqwest::Client;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::create_dir_all,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{LauncherError, tasks::TaskManager, ui::UiSender};

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const MCIM_API: &str = "https://mod.mcimirror.top";
const CURSEFORGE_GAME_ID: &str = "432";
const CURSEFORGE_MOD_CLASS: &str = "6";
const CURSEFORGE_MODPACK_CLASS: &str = "4471";
const CURSEFORGE_SHADER_CLASS: &str = "6552";
/// 每次最多展示的版本数量
const MAX_VERSIONS: usize = 30;

/// 版本下的一个可下载文件
#[derive(Clone)]
struct ResourceFile {
    id: String,
    name: String,
    game_versions: String,
    filename: String,
    url: String,
    sha1: Option<String>,
    size: Option<u64>,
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

pub struct ResourceManager {
    client: Client,
    /// 按 (来源, 类型, 项目 id) 缓存版本列表，下载时按版本 id 取文件
    files: HashMap<CacheKey, Vec<ResourceFile>>,
    /// 按 (来源, 类型, 项目 id) 缓存项目详情
    details: HashMap<CacheKey, ResourceDetails>,
    ui: UiSender,
}

impl ResourceManager {
    pub fn new(ui: UiSender) -> Result<Self, LauncherError> {
        let client = Client::builder()
            .user_agent(format!(
                "CEMCL/{} (https://github.com/a2559fb/CEMCL)",
                env!("CARGO_PKG_VERSION")
            ))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            client,
            files: HashMap::new(),
            details: HashMap::new(),
            ui,
        })
    }

    /// 搜索项目并更新 Resources 页
    pub async fn search(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        query: &str,
    ) -> Result<(), LauncherError> {
        let projects = match source {
            ResourceSource::Modrinth | ResourceSource::ModrinthMirror => {
                self.search_modrinth(source, kind, query).await?
            }
            ResourceSource::CurseForge => self.search_curseforge(kind, query).await?,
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
        installation: Option<&MCInstallation>,
        game_path: &Path,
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

        let instance = installation.map(|installation| instance_info(installation, game_path));
        let mc_version = instance.as_ref().and_then(|i| i.mc_version.as_deref());
        let loader = instance.as_ref().and_then(|i| i.loader.as_deref());
        let files = match source {
            ResourceSource::Modrinth | ResourceSource::ModrinthMirror => {
                self.versions_modrinth(source, kind, project, mc_version, loader)
                    .await?
            }
            ResourceSource::CurseForge => {
                self.versions_curseforge(kind, project, mc_version, loader)
                    .await?
            }
        };
        self.files.insert(key, files.clone());
        let list: Vec<ResourceVersion> = files.iter().map(i_resource_version).collect();
        if let Some(details) = details {
            self.ui
                .send(UIUpdate::SetResourceDetails(project.to_string(), details))?;
        }
        self.ui
            .send(UIUpdate::SetResourceVersions(project.to_string(), list))
    }

    async fn fetch_details(
        &self,
        source: ResourceSource,
        project: &str,
    ) -> Result<ResourceDetails, LauncherError> {
        match source {
            ResourceSource::Modrinth | ResourceSource::ModrinthMirror => {
                let json = self
                    .get_json(
                        &format!("{}/project/{project}", i_modrinth_base(source)),
                        &[],
                    )
                    .await?;
                Ok(parse_modrinth_details(&json))
            }
            ResourceSource::CurseForge => {
                let json = self
                    .get_json(&format!("{MCIM_API}/curseforge/v1/mods/{project}"), &[])
                    .await?;
                Ok(parse_curseforge_details(&json["data"]))
            }
        }
    }

    /// 将选中的版本加入下载队列
    pub fn download(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        project: &str,
        version: &str,
        installation: &MCInstallation,
        game_path: &Path,
        tasks: &TaskManager,
    ) -> Result<(), LauncherError> {
        let key = (source, kind, project.to_string());
        let file = self
            .files
            .get(&key)
            .and_then(|files| files.iter().find(|f| f.id == version))
            .ok_or_else(|| {
                LauncherError::ClientError(format!(
                    "version {version} of {project} is not in the cached list"
                ))
            })?;

        let instance = instance_info(installation, game_path);
        let dir = instance.game_dir.join(match kind {
            ResourceKind::Mod => "mods",
            ResourceKind::Shader => "shaderpacks",
            ResourceKind::Modpack => "modpacks",
        });
        let filename = Path::new(&file.filename)
            .file_name()
            .ok_or(LauncherError::FileNotFound)?;
        let save_path = dir.join(filename);
        create_dir_all(&dir)?;

        let mut task = TaskInfo::new(
            file.url.clone(),
            save_path,
            file.sha1.clone(),
            None,
            None,
            None,
            None,
            None,
        );
        task.expected_size = file.size;

        let id = format!("resource-{project}-{version}");
        tasks.downloader().add_taskset(id.clone(), vec![task]);
        tasks.downloader().start_taskset(id)?;
        Ok(())
    }

    async fn search_modrinth(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        query: &str,
    ) -> Result<Vec<ResourceProject>, LauncherError> {
        let facets = format!(
            "[[\"project_type:{}\"]]",
            match kind {
                ResourceKind::Mod => "mod",
                ResourceKind::Modpack => "modpack",
                ResourceKind::Shader => "shader",
            }
        );
        let json = self
            .get_json(
                &format!("{}/search", i_modrinth_base(source)),
                &[
                    ("query", query.to_string()),
                    ("limit", "20".to_string()),
                    ("index", "relevance".to_string()),
                    ("facets", facets),
                ],
            )
            .await?;

        let hits = json["hits"]
            .as_array()
            .ok_or_else(|| LauncherError::ClientError("Modrinth response has no hits".into()))?;
        Ok(hits.iter().filter_map(i_modrinth_project).collect())
    }

    async fn search_curseforge(
        &self,
        kind: ResourceKind,
        query: &str,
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
        if !query.is_empty() {
            params.push(("searchFilter", query.to_string()));
        }
        let json = self
            .get_json(&format!("{MCIM_API}/curseforge/v1/mods/search"), &params)
            .await?;

        let data = json["data"]
            .as_array()
            .ok_or_else(|| LauncherError::ClientError("CurseForge response has no data".into()))?;
        Ok(data.iter().filter_map(i_curseforge_project).collect())
    }

    async fn versions_modrinth(
        &self,
        source: ResourceSource,
        kind: ResourceKind,
        project: &str,
        mc_version: Option<&str>,
        loader: Option<&str>,
    ) -> Result<Vec<ResourceFile>, LauncherError> {
        let mut params = Vec::new();
        if let Some(mc_version) = mc_version {
            params.push(("game_versions", serde_json::json!([mc_version]).to_string()));
        }
        if kind == ResourceKind::Mod {
            if let Some(loader) = loader {
                params.push(("loaders", serde_json::json!([loader]).to_string()));
            }
        }

        let json = self
            .get_json(
                &format!("{}/project/{project}/version", i_modrinth_base(source)),
                &params,
            )
            .await?;
        let versions = json
            .as_array()
            .ok_or_else(|| LauncherError::ClientError("Modrinth response is not a list".into()))?;

        Ok(versions
            .iter()
            .filter_map(|version| i_modrinth_file(source, version))
            .take(MAX_VERSIONS)
            .collect())
    }

    async fn versions_curseforge(
        &self,
        kind: ResourceKind,
        project: &str,
        mc_version: Option<&str>,
        loader: Option<&str>,
    ) -> Result<Vec<ResourceFile>, LauncherError> {
        // MCIM 的该接口带查询参数会 502，取回全部文件后在本地按实例过滤
        let json = self
            .get_json(
                &format!("{MCIM_API}/curseforge/v1/mods/{project}/files"),
                &[],
            )
            .await?;
        let data = json["data"]
            .as_array()
            .ok_or_else(|| LauncherError::ClientError("CurseForge response has no data".into()))?;

        Ok(data
            .iter()
            .filter(|file| i_curseforge_matches(file, kind, mc_version, loader))
            .filter_map(i_curseforge_file)
            .take(MAX_VERSIONS)
            .collect())
    }

    async fn get_json(&self, url: &str, params: &[(&str, String)]) -> Result<Value, LauncherError> {
        let mut request = self.client.get(url);
        if !params.is_empty() {
            request = request.query(params);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            let detail = response.text().await.unwrap_or_default();
            return Err(LauncherError::ClientError(format!(
                "{status} from {url}: {detail}"
            )));
        }
        Ok(response.json().await?)
    }
}

fn i_modrinth_base(source: ResourceSource) -> &'static str {
    match source {
        ResourceSource::ModrinthMirror => "https://mod.mcimirror.top/modrinth/v2",
        _ => MODRINTH_API,
    }
}

fn i_modrinth_project(hit: &Value) -> Option<ResourceProject> {
    Some(ResourceProject {
        id: hit["project_id"].as_str()?.to_string(),
        name: hit["title"].as_str().unwrap_or_default().to_string(),
        description: hit["description"].as_str().unwrap_or_default().to_string(),
        author: hit["author"].as_str().unwrap_or_default().to_string(),
        downloads: format_downloads(hit["downloads"].as_u64().unwrap_or(0)),
    })
}

fn i_curseforge_project(node: &Value) -> Option<ResourceProject> {
    Some(ResourceProject {
        id: node["id"].as_u64()?.to_string(),
        name: node["name"].as_str().unwrap_or_default().to_string(),
        description: node["summary"].as_str().unwrap_or_default().to_string(),
        author: node["authors"]
            .as_array()
            .and_then(|authors| authors.first())
            .and_then(|author| author["name"].as_str())
            .unwrap_or_default()
            .to_string(),
        downloads: format_downloads(node["downloadCount"].as_u64().unwrap_or(0)),
    })
}

/// 解析 Modrinth 项目详情（`/project/{id}`）
pub fn parse_modrinth_details(node: &Value) -> ResourceDetails {
    let slug = node["slug"].as_str().unwrap_or_default();
    let project_type = node["project_type"].as_str().unwrap_or_default();
    let url = if slug.is_empty() || project_type.is_empty() {
        String::new()
    } else {
        format!("https://modrinth.com/{project_type}/{slug}")
    };
    ResourceDetails {
        name: node["title"].as_str().unwrap_or_default().to_string(),
        summary: node["description"].as_str().unwrap_or_default().to_string(),
        description: plain_markdown(node["body"].as_str().unwrap_or_default()),
        categories: i_join_names(node["categories"].as_array()),
        loaders: i_join_names(node["loaders"].as_array()),
        downloads: format_downloads(node["downloads"].as_u64().unwrap_or(0)),
        updated: i_date(&node["updated"]),
        license: node["license"]["name"]
            .as_str()
            .or_else(|| node["license"]["id"].as_str())
            .unwrap_or_default()
            .to_string(),
        url,
    }
}

/// 解析 CurseForge 项目详情（`/mods/{id}` 的 `data` 字段）
pub fn parse_curseforge_details(data: &Value) -> ResourceDetails {
    ResourceDetails {
        name: data["name"].as_str().unwrap_or_default().to_string(),
        summary: data["summary"].as_str().unwrap_or_default().to_string(),
        description: String::new(),
        categories: i_join_names(data["categories"].as_array()),
        loaders: String::new(),
        downloads: format_downloads(data["downloadCount"].as_u64().unwrap_or(0)),
        updated: i_date(&data["dateModified"]),
        license: String::new(),
        url: data["links"]["websiteUrl"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    }
}

/// 拼接分类/loader 名（Modrinth 是字符串数组，CurseForge 是带 `name` 的对象数组）
fn i_join_names(items: Option<&Vec<Value>>) -> String {
    let Some(items) = items else {
        return String::new();
    };
    items
        .iter()
        .filter_map(|item| item.as_str().or_else(|| item["name"].as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// ISO 时间取日期部分
fn i_date(value: &Value) -> String {
    let text = value.as_str().unwrap_or_default();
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

fn i_modrinth_file(source: ResourceSource, version: &Value) -> Option<ResourceFile> {
    let files = version["files"].as_array()?;
    let file = files
        .iter()
        .find(|file| file["primary"].as_bool().unwrap_or(false))
        .or_else(|| files.first())?;
    let filename = file["filename"].as_str()?.to_string();
    let project_id = version["project_id"].as_str()?;
    let url = if source == ResourceSource::ModrinthMirror {
        format!(
            "{MCIM_API}/data/{project_id}/versions/{}/{}",
            version["id"].as_str()?,
            encode_path_segment(&filename)
        )
    } else {
        file["url"].as_str()?.to_string()
    };
    Some(ResourceFile {
        id: version["id"].as_str()?.to_string(),
        name: version["version_number"]
            .as_str()
            .or_else(|| version["name"].as_str())
            .unwrap_or_default()
            .to_string(),
        game_versions: i_join_game_versions(version["game_versions"].as_array()),
        filename,
        url,
        sha1: file["hashes"]["sha1"].as_str().map(str::to_string),
        size: file["size"].as_u64(),
    })
}

fn i_curseforge_matches(
    file: &Value,
    kind: ResourceKind,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> bool {
    let Some(versions) = file["gameVersions"].as_array() else {
        return false;
    };
    let has = |wanted: &str| versions.iter().any(|v| v.as_str() == Some(wanted));
    if let Some(mc_version) = mc_version {
        if !has(mc_version) {
            return false;
        }
    }
    if kind != ResourceKind::Mod {
        return true;
    }
    match loader.map(i_loader_display) {
        // 没有 loader 信息的文件（如某些旧文件）也保留，交给用户判断
        Some(wanted) => has(wanted),
        None => true,
    }
}

fn i_curseforge_file(file: &Value) -> Option<ResourceFile> {
    let id = file["id"].as_u64()?;
    let filename = file["fileName"].as_str()?.to_string();
    let url = match file["downloadUrl"].as_str().filter(|url| !url.is_empty()) {
        Some(url) => url.to_string(),
        // 作者禁止第三方分发时官方接口不给 downloadUrl，改用 MCIM 文件 CDN
        None => format!(
            "{MCIM_API}/files/{}/{}/{}",
            id / 1000,
            id % 1000,
            encode_path_segment(&filename)
        ),
    };
    Some(ResourceFile {
        id: id.to_string(),
        name: file["displayName"]
            .as_str()
            .or_else(|| file["fileName"].as_str())
            .unwrap_or_default()
            .to_string(),
        game_versions: i_join_game_versions(file["gameVersions"].as_array()),
        filename,
        url,
        sha1: file["hashes"]
            .as_array()
            .and_then(|hashes| hashes.iter().find(|hash| hash["algo"].as_u64() == Some(1)))
            .and_then(|hash| hash["value"].as_str())
            .map(str::to_string),
        size: file["fileLength"].as_u64(),
    })
}

fn i_join_game_versions(versions: Option<&Vec<Value>>) -> String {
    let Some(versions) = versions else {
        return String::new();
    };
    let mut result = Vec::new();
    for version in versions {
        let Some(version) = version.as_str() else {
            continue;
        };
        // CurseForge 的 gameVersions 混有 Client/Server/loader 名称，只展示版本号
        if version.starts_with(|c: char| c.is_ascii_digit()) {
            result.push(version);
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
    let version_dir = game_path.join("versions").join(&installation.version);
    let mut mc_version = None;
    let mut loader = None;
    let mut path = version_dir.join(format!("{}.json", installation.version));

    // profile JSON 通过 inheritsFrom 指向原版；沿链找到原版 id
    for depth in 0..8 {
        let Ok(text) = std::fs::read_to_string(&path) else {
            break;
        };
        let Ok(json) = serde_json::from_str::<Value>(&text) else {
            break;
        };
        if let Some(id) = json["id"].as_str() {
            if depth == 0 {
                loader = loader_from_id(id).map(str::to_string);
            }
            if looks_like_mc_version(id) {
                mc_version = Some(id.to_string());
            }
        }
        let Some(parent) = json["inheritsFrom"].as_str() else {
            break;
        };
        let Some(versions_dir) = path.parent().and_then(Path::parent) else {
            break;
        };
        path = versions_dir.join(parent).join(format!("{parent}.json"));
    }

    InstanceInfo {
        mc_version,
        loader,
        game_dir: if installation.separated {
            version_dir
        } else {
            game_path.to_path_buf()
        },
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
