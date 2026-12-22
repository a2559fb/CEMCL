//! Modrinth 更新：先解析完整依赖图，再暂存并校验所有文件，最后提交。

use crate::{
    LauncherError,
    mods::{jar, publish},
    resources::InstanceInfo,
};
use reqwest::{Client, RequestBuilder, StatusCode, Url};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha512};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, task::spawn_blocking};

const API: &str = "https://api.modrinth.com/v2";
const MAX_PROJECTS: usize = 256;
const MAX_SIZE: u64 = 512 * 1024 * 1024;
type Result<T> = std::result::Result<T, LauncherError>;
type Inventory = BTreeMap<String, String>;

fn error(message: impl Into<String>) -> LauncherError {
    LauncherError::Mod(message.into())
}

#[derive(Deserialize)]
struct Version {
    id: String,
    project_id: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    date_published: String,
    files: Vec<Artifact>,
    dependencies: Vec<Dependency>,
}

#[derive(Clone, Deserialize)]
struct Dependency {
    dependency_type: String,
    project_id: Option<String>,
    version_id: Option<String>,
}

#[derive(Deserialize)]
struct Artifact {
    filename: String,
    url: String,
    primary: bool,
    size: u64,
    hashes: Hashes,
}

#[derive(Deserialize)]
struct Hashes {
    sha512: String,
}

struct Installed {
    name: String,
    version: Version,
}

struct Change {
    old: Option<String>,
    name: String,
    artifact: Artifact,
}

fn check_name(name: &str) -> Result<()> {
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    if jar(name).is_none()
        || name.starts_with(['.', ' '])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || ["COM", "LPT"].iter().any(|prefix| {
            device
                .strip_prefix(prefix)
                .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
        })
    {
        return Err(error(format!("Unsafe mod filename: {name:?}")));
    }
    Ok(())
}

fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(error(format!("Invalid Modrinth ID: {id:?}")));
    }
    Ok(())
}

fn inventory(dir: &Path) -> Result<Inventory> {
    if !dir.symlink_metadata()?.is_dir() {
        return Err(error("Expected a real mods directory"));
    }
    let mut files = Inventory::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if jar(&name.to_string_lossy()).is_none() {
            continue;
        }
        let name = name
            .into_string()
            .map_err(|_| error("Invalid mod filename"))?;
        check_name(&name)?;
        if !entry.file_type()?.is_file() {
            return Err(error(format!("Not a regular mod file: {name}")));
        }
        let mut hasher = Sha512::new();
        let mut input = fs::File::open(entry.path())?;
        let mut buf = [0; 65536];
        loop {
            let n = io::Read::read(&mut input, &mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        files.insert(name, utils::to_hex(&hasher.finalize()));
    }
    Ok(files)
}

async fn metadata<T: serde::de::DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    let response = request.send().await?.error_for_status()?;
    if response.status() != StatusCode::OK {
        return Err(error("Unexpected Modrinth API status"));
    }
    Ok(response.json().await?)
}

struct Resolver<'a> {
    client: Client,
    api: &'a str,
    game: &'a str,
    loader: &'a str,
}

impl Resolver<'_> {
    fn compatible(&self, v: &Version) -> bool {
        v.game_versions.iter().any(|s| s == self.game) && v.loaders.iter().any(|s| s == self.loader)
    }

    async fn installed(&self, files: &Inventory) -> Result<HashMap<String, Installed>> {
        let mut installed = HashMap::new();
        // 同一摘要只会返回一个版本，不能让第二份文件被当成未知模组。
        if files.values().collect::<HashSet<_>>().len() != files.len() {
            return Err(error("Duplicate installed mod hashes"));
        }
        let entries: Vec<_> = files.iter().collect();
        for batch in entries.chunks(100) {
            let hashes: Vec<_> = batch.iter().map(|(_, hash)| hash).collect();
            let mut found: HashMap<String, Version> = metadata(
                self.client
                    .post(format!("{}/version_files", self.api))
                    .json(&json!({"algorithm": "sha512", "hashes": hashes})),
            )
            .await?;
            for &(name, hash) in batch {
                let Some(version) = found.remove(hash) else {
                    continue; // 本地文件可能不在 Modrinth 上发布。
                };
                if !version.files.iter().any(|f| f.hashes.sha512 == *hash) {
                    return Err(error(format!("Modrinth hash mismatch for {name}")));
                }
                check_id(&version.project_id)?;
                check_id(&version.id)?;
                let project = version.project_id.clone();
                let item = Installed {
                    name: name.clone(),
                    version,
                };
                if installed.insert(project.clone(), item).is_some() {
                    return Err(error(format!("Multiple installed versions of {project}")));
                }
            }
        }
        Ok(installed)
    }

    async fn latest(&self, project: &str) -> Result<Version> {
        check_id(project)?;
        let versions: Vec<Version> = metadata(
            self.client
                .get(format!("{}/project/{project}/version", self.api))
                .query(&[
                    ("game_versions", json!([self.game]).to_string()),
                    ("loaders", json!([self.loader]).to_string()),
                ]),
        )
        .await?;
        versions
            .into_iter()
            .filter(|v| v.project_id == project && self.compatible(v))
            .max_by(|a, b| a.date_published.cmp(&b.date_published))
            .ok_or_else(|| error(format!("No compatible version of {project}")))
    }

    async fn pinned(&self, id: &str) -> Result<Version> {
        check_id(id)?;
        let version: Version =
            metadata(self.client.get(format!("{}/version/{id}", self.api))).await?;
        if version.id != id || !self.compatible(&version) {
            return Err(error(format!("Incompatible required version: {id}")));
        }
        Ok(version)
    }

    async fn plan(&self, files: &Inventory, file: &str, update: bool) -> Result<Vec<Change>> {
        let mut installed = self.installed(files).await?;
        let root = installed
            .iter()
            .find(|(_, item)| item.name == file)
            .map(|(id, _)| id.clone())
            .ok_or_else(|| error(format!("Unknown Modrinth file: {file}")))?;
        let mut pending = vec![Dependency {
            dependency_type: "required".into(),
            project_id: Some(root.clone()),
            version_id: None,
        }];
        // 反向依赖可能只有 version_id；保留替换前的项目归属。
        let mut owners = HashMap::new();
        for (project, item) in &installed {
            if owners
                .insert(item.version.id.clone(), project.clone())
                .is_some()
            {
                return Err(error("Duplicate installed version ID"));
            }
        }
        let mut selected: HashMap<String, Version> = HashMap::new();
        let mut changes = Vec::new();
        // 精确版本优先；按项目去重，回边仍须检查版本约束。
        while let Some(dep) = pending.pop() {
            if let Some(project) = &dep.project_id
                && let Some(version) = selected.get(project)
            {
                if dep
                    .version_id
                    .as_ref()
                    .is_some_and(|pin| pin != &version.id)
                {
                    return Err(error(format!("Conflicting versions for {project}")));
                }
                continue;
            }
            let pinned = match &dep.version_id {
                Some(id) => Some(self.pinned(id).await?),
                None => None,
            };
            let project = dep
                .project_id
                .or_else(|| pinned.as_ref().map(|v| v.project_id.clone()))
                .ok_or_else(|| error("Required dependency has no project or version ID"))?;
            check_id(&project)?;
            if pinned.as_ref().is_some_and(|v| v.project_id != project) {
                return Err(error(format!(
                    "Wrong project for pinned version of {project}"
                )));
            }
            if let Some(version) = selected.get(&project) {
                if dep.version_id.as_ref() != Some(&version.id) {
                    return Err(error(format!("Conflicting versions for {project}")));
                }
                continue;
            }
            if selected.len() >= MAX_PROJECTS {
                return Err(error("Too many required mods"));
            }
            let current = installed.remove(&project);
            if project != root
                && !file.ends_with(".disabled")
                && current
                    .as_ref()
                    .is_some_and(|i| i.name.ends_with(".disabled"))
            {
                return Err(error(format!("Required mod is disabled: {project}")));
            }
            let old = current.as_ref().map(|i| i.name.clone());
            let (mut version, download) = match (current, pinned) {
                (Some(item), pin) if !update => {
                    if pin.is_some_and(|v| v.id != item.version.id) {
                        return Err(error(format!(
                            "Installed version conflicts with pin: {project}"
                        )));
                    }
                    (item.version, false)
                }
                (item, Some(pin)) => {
                    let changed = item.is_none_or(|i| i.version.id != pin.id);
                    (pin, changed)
                }
                (item, None) => {
                    let latest = self.latest(&project).await?;
                    match item {
                        Some(i)
                            if i.version.id == latest.id
                                || (self.compatible(&i.version)
                                    && i.version.date_published > latest.date_published) =>
                        {
                            (i.version, false)
                        }
                        _ => (latest, true),
                    }
                }
            };
            if !self.compatible(&version) {
                return Err(error(format!("Incompatible installed mod: {project}")));
            }
            pending.extend(
                version
                    .dependencies
                    .iter()
                    .filter(|d| d.dependency_type == "required")
                    .cloned(),
            );
            pending.sort_by_key(|d| d.version_id.is_some());
            check_id(&version.id)?;
            if owners
                .insert(version.id.clone(), project.clone())
                .is_some_and(|p| p != project)
            {
                return Err(error("Version ID belongs to another project"));
            }
            if download {
                let artifact = version
                    .files
                    .drain(..)
                    .filter(|f| f.filename.to_ascii_lowercase().ends_with(".jar"))
                    .max_by_key(|f| f.primary)
                    .ok_or_else(|| error(format!("No jar for {project}")))?;
                check_name(&artifact.filename)?;
                let mut name = artifact.filename.clone();
                if old.as_ref().is_some_and(|s| s.ends_with(".disabled")) {
                    name.push_str(".disabled");
                }
                changes.push(Change {
                    old,
                    name,
                    artifact,
                });
            }
            selected.insert(project, version);
        }
        for item in installed
            .values()
            .filter(|i| !i.name.ends_with(".disabled"))
        {
            for dep in &item.version.dependencies {
                if dep.dependency_type == "required"
                    && let Some(pin) = &dep.version_id
                    && let Some(project) = dep.project_id.as_ref().or_else(|| owners.get(pin))
                    && let Some(next) = selected.get(project)
                    && &next.id != pin
                {
                    return Err(error(format!(
                        "{} requires {project} version {pin}",
                        item.name
                    )));
                }
            }
        }
        let all: Vec<_> = selected
            .values()
            .chain(
                installed
                    .values()
                    .filter(|i| !i.name.ends_with(".disabled"))
                    .map(|i| &i.version),
            )
            .collect();
        for v in &all {
            for dep in v
                .dependencies
                .iter()
                .filter(|d| d.dependency_type == "incompatible")
            {
                if let Some(other) = all.iter().find(|other| {
                    (selected.contains_key(&v.project_id)
                        || selected.contains_key(&other.project_id))
                        && dep.version_id.as_ref().map_or_else(
                            || dep.project_id.as_ref() == Some(&other.project_id),
                            |id| id == &other.id,
                        )
                }) {
                    return Err(error(format!(
                        "Incompatible mods: {} and {}",
                        v.project_id, other.project_id
                    )));
                }
            }
        }
        Ok(changes)
    }

    async fn download(&self, artifact: &Artifact, path: &Path) -> Result<()> {
        let url = Url::parse(&artifact.url).map_err(|_| error("Invalid mod URL"))?;
        let trusted = if self.api == API {
            url.scheme() == "https"
                && url.host_str() == Some("cdn.modrinth.com")
                && url.port().is_none()
        } else {
            Url::parse(self.api).is_ok_and(|api| api.origin() == url.origin())
        };
        if !trusted
            || !url.username().is_empty()
            || url.password().is_some()
            || !(1..=MAX_SIZE).contains(&artifact.size)
            || artifact.hashes.sha512.len() != 128
            || !artifact
                .hashes
                .sha512
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(error(format!(
                "Invalid download metadata: {}",
                artifact.filename
            )));
        }
        let mut response = self.client.get(url).send().await?.error_for_status()?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(error("Unexpected mod download status"));
        }
        let mut out = tokio::fs::File::create_new(path).await?;
        let mut hash = Sha512::new();
        let mut size = 0;
        while let Some(chunk) = response.chunk().await? {
            size += chunk.len() as u64;
            if size > artifact.size {
                return Err(error(format!("Oversized jar: {}", artifact.filename)));
            }
            hash.update(&chunk);
            out.write_all(&chunk).await?;
        }
        out.flush().await?;
        out.sync_all().await?;
        if size != artifact.size || utils::to_hex(&hash.finalize()) != artifact.hashes.sha512 {
            return Err(error(format!(
                "Mod verification failed: {}",
                artifact.filename
            )));
        }
        Ok(())
    }
}

fn commit(
    dir: PathBuf,
    files: Inventory,
    stage: tempfile::TempDir,
    changes: Vec<Change>,
) -> Result<()> {
    if inventory(&dir)? != files {
        return Err(error("Installed mods changed during resolution"));
    }
    let mut backups = Vec::new();
    let mut created = Vec::new();
    let result = (|| -> io::Result<()> {
        for (index, change) in changes.iter().enumerate() {
            if let Some(old) = &change.old {
                let backup = stage.path().join(format!("old-{index}"));
                let original = dir.join(old);
                fs::rename(&original, &backup)?;
                backups.push((backup, original));
            }
            let target = dir.join(&change.name);
            publish(&stage.path().join(index.to_string()), &target)?;
            created.push(target);
        }
        Ok(())
    })();
    if let Err(cause) = result {
        let mut failed = false;
        for target in created {
            failed |= fs::remove_file(target).is_err();
        }
        for (backup, original) in backups {
            failed |= publish(&backup, &original).is_err();
        }
        if failed {
            return Err(error(format!(
                "Rollback failed ({cause}); backups: {}",
                stage.keep().display()
            )));
        }
        return Err(cause.into());
    }
    Ok(())
}

/// 更新选中模组及其必需依赖，或仅补齐缺失的必需依赖。
pub async fn resolve(instance: &InstanceInfo, file: &str, update: bool) -> Result<()> {
    resolve_at(instance, file, update, API).await
}

/// 离线集成测试只允许指定本机端口，文件下载也必须同源。
#[doc(hidden)]
pub async fn resolve_loopback(
    instance: &InstanceInfo,
    file: &str,
    update: bool,
    port: u16,
) -> Result<()> {
    let api = format!("http://127.0.0.1:{port}/v2");
    resolve_at(instance, file, update, &api).await
}

async fn resolve_at(instance: &InstanceInfo, file: &str, update: bool, api: &str) -> Result<()> {
    check_name(file)?;
    let mut client = Client::builder();
    if api != API {
        client = client.no_proxy();
    }
    let resolver = Resolver {
        game: instance
            .mc_version
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| error("Unknown Minecraft version"))?,
        loader: instance
            .loader
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| error("Unknown mod loader"))?,
        client: client
            .user_agent(concat!(
                "CEMCL/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/a2559fb/CEMCL)"
            ))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(120))
            .build()?,
        api,
    };
    let dir = instance.game_dir.join("mods");
    let scan = dir.clone();
    let files = spawn_blocking(move || inventory(&scan))
        .await
        .map_err(|e| error(e.to_string()))??;
    if !files.contains_key(file) {
        return Err(error(format!("Mod not installed: {file}")));
    }
    let changes = resolver.plan(&files, file, update).await?;
    if changes.is_empty() {
        return Ok(());
    }
    let mut names = HashSet::new();
    let mut hashes: HashSet<_> = files.values().collect();
    for change in &changes {
        if !hashes.insert(&change.artifact.hashes.sha512) {
            return Err(error(format!("Duplicate mod hash: {}", change.name)));
        }
        let key = jar(&change.name).unwrap().to_lowercase();
        if !names.insert(key.clone())
            || files.keys().any(|name| {
                Some(name) != change.old.as_ref() && jar(name).unwrap().to_lowercase() == key
            })
        {
            return Err(error(format!("Mod filename conflict: {}", change.name)));
        }
    }
    let stage = tempfile::Builder::new()
        .prefix(".cemcl-")
        .tempdir_in(&dir)?;
    for (index, change) in changes.iter().enumerate() {
        resolver
            .download(&change.artifact, &stage.path().join(index.to_string()))
            .await?;
    }
    spawn_blocking(move || commit(dir, files, stage, changes))
        .await
        .map_err(|e| error(e.to_string()))?
}
