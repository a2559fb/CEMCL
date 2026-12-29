//! Version Manager

use frontend::game::MCInfo;
use log::{error, warn};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fs::{File, exists, read_to_string, remove_dir_all, write},
    io::BufReader,
    path::{Path, PathBuf},
};

use mc::{MCInstallation, manifest::MCDL};
use utils::list_dir;

use crate::{LauncherError, resources::instance_info};

#[derive(Clone)]
pub struct ConfigMC {
    /// 默认游戏窗口高度
    pub height: u32,
    /// .minecraft位置
    pub path: PathBuf,
    /// 默认游戏窗口宽度
    pub width: u32,
    /// 默认封装器
    pub wrapper: String,
    /// 默认JVM最小内存
    pub xms: String,
    /// 默认JVM最大内存
    pub xmx: String,
}

pub struct VersionManager {
    version_list: Vec<MCInstallation>,
    current_index: u32,
    config: ConfigMC,
}

impl Default for ConfigMC {
    fn default() -> Self {
        ConfigMC {
            height: 600,
            path: PathBuf::from(".minecraft"),
            width: 800,
            wrapper: String::new(),
            xms: String::from("1G"),
            xmx: String::from("2G"),
        }
    }
}

impl VersionManager {
    pub fn new(config: ConfigMC) -> Result<Self, LauncherError> {
        let (version_list, current_index, cleaned) = VersionManager::i_load(config.clone())?;

        let mut manager = Self {
            config,
            version_list,
            current_index,
        };

        manager.i_restore_active();
        if cleaned {
            // 启动时删除了 versions.json 中的无效项，写回文件
            if let Err(e) = manager.save() {
                error!("{e}");
            }
            if let Err(e) = manager.save_launcher_profiles() {
                error!("{e}");
            }
        }

        Ok(manager)
    }

    fn i_entry(&self, index: u32) -> Result<&MCInstallation, LauncherError> {
        self.version_list
            .get(index as usize)
            .ok_or_else(|| LauncherError::Mod(format!("Unknown instance index: {index}")))
    }

    pub fn add(&mut self, version: &MCInstallation) -> Result<(), LauncherError> {
        if version.instance_id.is_some() {
            return Err(LauncherError::Mod("Expected a physical version".into()));
        }
        self.i_insert(version.clone())
    }

    fn i_insert(&mut self, version: MCInstallation) -> Result<(), LauncherError> {
        let id = version.key();
        if !MCInstallation::valid_id(version.id())
            || self
                .version_list
                .iter()
                .any(|v| v.key().eq_ignore_ascii_case(&id))
        {
            return Err(LauncherError::Mod(format!(
                "Invalid or duplicate instance: {id}"
            )));
        }
        let pos = self.version_list.partition_point(|v| v.key() < id);
        let current = self.current_index;
        if !self.version_list.is_empty() && pos <= current as usize {
            self.current_index += 1;
        }
        self.version_list.insert(pos, version);
        if let Err(err) = self.save() {
            self.version_list.remove(pos);
            self.current_index = current;
            return Err(err);
        }
        self.save_launcher_profiles()
    }

    /// The UI provides the localized name pattern. Numbering restarts for each group.
    pub fn add_auto_instance(&mut self, source: u32, pattern: &str) -> Result<(), LauncherError> {
        let group = self.i_entry(source)?.version.clone();
        if !pattern.contains("{n}") {
            return Err(LauncherError::GameConfigError);
        }
        for n in 1..=u32::MAX {
            let id = pattern.replace("{n}", &n.to_string());
            if self.i_occupied(&group, &id, None)? {
                continue;
            }
            self.create_instance(source, &id)?;
            let key = format!("{group}/{id}");
            let index = self
                .version_list
                .binary_search_by(|v| v.key().cmp(&key))
                .map_err(|_| LauncherError::OutOfRange)?;
            return self.set_current_index(index as u32);
        }
        Err(LauncherError::FileAlreadyExists)
    }

    fn i_occupied(
        &self,
        group: &str,
        id: &str,
        except: Option<u32>,
    ) -> Result<bool, LauncherError> {
        let dir = i_instance_path(&self.config.path, group, id)?;
        // Reserve both localized default labels even when the UI language changes.
        if id.eq_ignore_ascii_case("Default") || id == "默认" {
            return Ok(true);
        }
        Ok(self.version_list.iter().enumerate().any(|(i, v)| {
            Some(i as u32) != except
                && v.version == group
                && v.instance_id
                    .as_ref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(id))
        }) || exists(dir)?)
    }

    pub fn create_instance(&mut self, source: u32, id: &str) -> Result<(), LauncherError> {
        let mut instance = self.i_entry(source)?.clone();
        if instance.instance_id.is_some() || !instance.separated {
            return Err(LauncherError::Mod(
                "Enable isolation on the default instance first".into(),
            ));
        }
        let dir = i_instance_path(&self.config.path, &instance.version, id)?;
        if self.i_occupied(&instance.version, id, None)? {
            return Err(LauncherError::Mod(format!(
                "Invalid or occupied instance: {id}"
            )));
        }
        // Reserve the actual directory before persisting (including case/Unicode aliases on disk).
        std::fs::create_dir_all(self.config.path.join("instances").join(&instance.version))?;
        std::fs::create_dir(&dir)?;
        instance.instance_id = Some(id.to_owned());
        instance.separated = true;
        let result = self.i_insert(instance);
        if result.is_err() {
            let _ = std::fs::remove_dir(dir);
        }
        result
    }

    /// 确保版本组的默认实例已启用版本隔离，并返回其当前索引。
    pub fn ensure_isolated_default(&mut self, group: &str) -> Result<u32, LauncherError> {
        let index = self
            .i_default(group)
            .ok_or(LauncherError::GameConfigError)?;
        if !self.version_list[index].separated {
            let mut updated = self.version_list[index].clone();
            updated.separated = true;
            self.i_replace(index as u32, updated)?;
        }
        Ok(index as u32)
    }

    /// 为整合包创建具名隔离实例（重名时自动追加序号），返回新建实例的 `key()`。
    pub fn create_named_instance(
        &mut self,
        group: &str,
        base_name: &str,
        description: &str,
    ) -> Result<String, LauncherError> {
        let default_index = self.ensure_isolated_default(group)?;
        let base = crate::modpack::sanitize_instance_name(base_name);
        let mut chosen = None;
        for n in 1..=u32::MAX {
            let candidate = if n == 1 {
                base.clone()
            } else {
                format!("{base} {n}")
            };
            if !self.i_occupied(group, &candidate, None)? {
                chosen = Some(candidate);
                break;
            }
        }
        let id = chosen.ok_or(LauncherError::FileAlreadyExists)?;
        self.create_instance(default_index, &id)?;
        let key = format!("{group}/{id}");
        let index = self
            .version_list
            .binary_search_by(|v| v.key().cmp(&key))
            .map_err(|_| LauncherError::OutOfRange)?;
        if !description.is_empty() {
            let mut updated = self.version_list[index].clone();
            updated.description = description.to_owned();
            self.i_replace(index as u32, updated)?;
        }
        let final_index = self
            .version_list
            .binary_search_by(|v| v.key().cmp(&key))
            .map_err(|_| LauncherError::OutOfRange)?;
        self.set_current_index(final_index as u32)?;
        Ok(key)
    }

    /// 复制实例配置与数据目录为新的隔离实例；默认实例要求已开启版本隔离，并跳过版本本体 jar/json 与 natives。
    pub fn duplicate_instance(&mut self, source: u32, pattern: &str) -> Result<(), LauncherError> {
        let src = self.i_entry(source)?.clone();
        if !pattern.contains("{n}") {
            return Err(LauncherError::GameConfigError);
        }
        let default_idx = self
            .i_default(&src.version)
            .ok_or(LauncherError::GameConfigError)?;
        if !self.version_list[default_idx].separated {
            return Err(LauncherError::Mod(
                "Enable isolation on the default instance first".into(),
            ));
        }
        let mut chosen_id = None;
        for n in 1..=u32::MAX {
            let candidate = pattern.replace("{n}", &n.to_string());
            if !self.i_occupied(&src.version, &candidate, None)? {
                chosen_id = Some(candidate);
                break;
            }
        }
        let id = chosen_id.ok_or(LauncherError::FileAlreadyExists)?;
        let dst_dir = i_instance_path(&self.config.path, &src.version, &id)?;
        let src_dir = src.game_dir(&self.config.path);
        std::fs::create_dir_all(self.config.path.join("instances").join(&src.version))?;
        std::fs::create_dir(&dst_dir)?;

        let copy_res = if src_dir.is_dir() {
            i_copy_instance_dir(
                &src_dir,
                &dst_dir,
                src.instance_id.is_none(),
                &src.version,
                true,
            )
        } else {
            Ok(())
        };
        if let Err(err) = copy_res {
            let _ = remove_dir_all(&dst_dir);
            return Err(err);
        }

        let mut cloned_icon = None;
        if let Some(icon) = &src.icon {
            let icon_path = Path::new(icon);
            if icon_path.is_file() {
                match import_instance_icon(icon_path, Path::new("instance_icons")) {
                    Ok(new_path) => cloned_icon = Some(new_path),
                    Err(e) => warn!("Could not duplicate instance icon: {e}"),
                }
            }
        }

        let mut instance = src;
        instance.instance_id = Some(id.clone());
        instance.separated = true;
        instance.icon = cloned_icon.clone();
        let key = instance.key();
        if let Err(err) = self.i_insert(instance) {
            let _ = remove_dir_all(&dst_dir);
            if let Some(path) = cloned_icon {
                let _ = std::fs::remove_file(path);
            }
            return Err(err);
        }
        let index = self
            .version_list
            .binary_search_by(|v| v.key().cmp(&key))
            .map_err(|_| LauncherError::OutOfRange)?;
        self.set_current_index(index as u32)
    }

    fn i_default(&self, group: &str) -> Option<usize> {
        self.version_list
            .binary_search_by(|v| v.key().as_str().cmp(group))
            .ok()
            .filter(|&i| self.version_list[i].instance_id.is_none())
    }

    pub fn active(&self, index: u32) -> bool {
        self.version_list.get(index as usize).is_some_and(|v| {
            v.instance_id.is_none()
                || self
                    .i_default(&v.version)
                    .is_some_and(|i| self.version_list[i].separated)
        })
    }

    fn i_restore_active(&mut self) {
        if !self.active(self.current_index) {
            self.current_index = self
                .version_list
                .get(self.current_index as usize)
                .and_then(|v| self.i_default(&v.version))
                .unwrap_or(0) as u32;
        }
    }

    /// Only the default entry owns the profile binding. All data directories remain stable.
    pub fn switch_loader(&mut self, index: u32, target: &str) -> Result<(), LauncherError> {
        let mut group = self.i_entry(index)?.clone();
        if group.instance_id.is_some() || !MCInstallation::valid_id(target) {
            return Err(LauncherError::GameConfigError);
        }
        let root = &self.config.path;
        let old = instance_info(&group, root);
        let Some(mc) = old.mc_version else {
            return Err(LauncherError::GameConfigError);
        };
        group.loader_profile = (target != group.version).then(|| target.to_owned());
        let next = instance_info(&group, root);
        if old.loader.is_none()
            || old.loader != next.loader
            || next.mc_version.as_ref() != Some(&mc)
            || mc::manifest::installed_profile(root, &[target.to_owned()], &mc).is_none()
        {
            return Err(LauncherError::Mod(format!(
                "Incompatible loader profile: {target}"
            )));
        }
        if !self.contains(target) {
            write(
                root.join("versions").join(target).join(".cemcl-loader"),
                b"",
            )?;
        }
        self.i_replace(index, group)
    }

    pub fn del(&mut self, index: u32) -> Result<(), LauncherError> {
        if !self.active(index) {
            return Err(LauncherError::OutOfRange);
        }
        let entry = self.i_entry(index)?;
        let id = entry
            .instance_id
            .as_deref()
            .ok_or(LauncherError::GameConfigError)?;
        let path = i_instance_path(&self.config.path, &entry.version, id)?;
        let icon_candidates: Vec<String> = entry.icon.iter().cloned().collect();
        let key = entry.key();
        let saved = self.i_preserve_saves(std::slice::from_ref(&path))?;
        if let Err(err) = self.i_delete(vec![path], |v| v.key() == key) {
            self.i_restore_saves(saved);
            return Err(err);
        }
        self.i_cleanup_orphan_icons(icon_candidates);
        Ok(())
    }

    /// Only the explicitly confirmed version action may remove a default instance.
    pub fn del_version(&mut self, group: &str) -> Result<(), LauncherError> {
        if self.i_default(group).is_none() || !MCInstallation::valid_id(group) {
            return Err(LauncherError::GameConfigError);
        }
        if self
            .version_list
            .iter()
            .any(|v| v.version != group && v.loader_profile.as_deref() == Some(group))
        {
            return Err(LauncherError::Mod(format!("Version in use: {group}")));
        }
        let root = &self.config.path;
        let dir = root.join("versions");
        if dir.is_symlink() || dir.join(group).is_symlink() {
            return Err(LauncherError::GameConfigError);
        }
        // An installer may already have written a child profile outside the in-memory list.
        for name in list_dir(&dir)? {
            let path = i_profile_path(root, &name);
            if name == group || !path.is_file() {
                continue;
            }
            let meta: serde_json::Value = serde_json::from_str(&read_to_string(path)?)?;
            if meta["inheritsFrom"].as_str() == Some(group) {
                return Err(LauncherError::Mod(format!("{name} inherits from {group}")));
            }
        }
        // Never delete game_dir() for a non-isolated default: it is the shared game root.
        let mut paths = vec![dir.join(group)];
        let mut icon_candidates = Vec::new();
        for child in self.version_list.iter().filter(|v| v.version == group) {
            if let Some(icon) = &child.icon {
                icon_candidates.push(icon.clone());
            }
            if let Some(name) = &child.instance_id {
                paths.push(i_instance_path(root, group, name)?);
            }
        }
        let parent = root.join("instances").join(group);
        // Also export saves left by an earlier isolated run of a currently shared default.
        let saved = self.i_preserve_saves(&paths)?;
        if let Err(err) = self.i_delete(paths, |v| v.version == group) {
            self.i_restore_saves(saved);
            return Err(err);
        }
        // Leave unrelated files in the group directory alone.
        if !parent.is_symlink() && !self.config.path.join("instances").is_symlink() {
            let _ = std::fs::remove_dir(parent);
        }
        self.i_cleanup_orphan_icons(icon_candidates);
        Ok(())
    }

    fn i_preserve_saves(&self, dirs: &[PathBuf]) -> Result<SaveMoves, LauncherError> {
        let global = self.config.path.join("saves");
        let mut done = SaveMoves {
            global: global.clone(),
            created_global: false,
            entries: Vec::new(),
        };
        let result = (|| -> Result<(), LauncherError> {
            for dir in dirs {
                let saves = dir.join("saves");
                if saves == done.global || !exists(&saves)? {
                    continue;
                }
                let meta = std::fs::symlink_metadata(&saves)?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    continue;
                }
                let mut names: Vec<_> = std::fs::read_dir(&saves)?
                    .map(|entry| entry.map(|entry| entry.file_name()))
                    .collect::<Result<_, _>>()?;
                names.sort();
                for name in names {
                    if !done.created_global {
                        if !exists(&done.global)? {
                            std::fs::create_dir_all(&done.global)?;
                            done.created_global = true;
                        } else if !done.global.is_dir() {
                            return Err(LauncherError::Mod(format!(
                                "Saves path is not a directory: {}",
                                done.global.display()
                            )));
                        }
                    }
                    let source = saves.join(&name);
                    let target = i_free_save_path(&done.global, &name)?;
                    std::fs::rename(&source, &target)?;
                    done.entries.push((source, target));
                }
            }
            Ok(())
        })();
        if let Err(err) = result {
            self.i_restore_saves(done);
            return Err(err);
        }
        Ok(done)
    }

    fn i_restore_saves(&self, saved: SaveMoves) {
        for (source, target) in saved.entries.into_iter().rev() {
            if let Some(parent) = source.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                error!("Could not recreate {}: {e}", parent.display());
                continue;
            }
            if let Err(e) = std::fs::rename(&target, &source) {
                error!(
                    "Could not restore save {} from {}: {e}",
                    source.display(),
                    target.display()
                );
            }
        }
        if saved.created_global
            && let Err(e) = std::fs::remove_dir(&saved.global)
        {
            warn!("Could not remove {}: {e}", saved.global.display());
        }
    }

    fn i_delete(
        &mut self,
        paths: Vec<PathBuf>,
        remove: impl Fn(&MCInstallation) -> bool,
    ) -> Result<(), LauncherError> {
        // Keep staged files recoverable even if restoring one of the directories fails.
        let staging = tempfile::Builder::new()
            .prefix(".cemcl-delete-")
            .tempdir_in(&self.config.path)?
            .keep();
        let mut moved = Vec::new();
        let previous = self.version_list.clone();
        let current = self.current_index;
        let mut changed = false;
        let result = (|| -> Result<(), LauncherError> {
            for path in paths {
                if exists(&path)? {
                    let target = staging.join(moved.len().to_string());
                    std::fs::rename(&path, &target)?;
                    moved.push((path, target));
                }
            }
            let before = previous
                .iter()
                .take(current as usize)
                .filter(|v| !remove(v))
                .count();
            self.version_list.retain(|v| !remove(v));
            self.current_index = before.min(self.version_list.len().saturating_sub(1)) as u32;
            self.i_restore_active();
            changed = true;
            self.save()?;
            self.save_launcher_profiles()
        })();
        if let Err(err) = result {
            self.version_list = previous;
            self.current_index = current;
            for (path, target) in moved.into_iter().rev() {
                if let Err(e) = std::fs::rename(&target, &path) {
                    error!(
                        "Failed to restore {} from {}: {e}",
                        path.display(),
                        target.display()
                    );
                }
            }
            let _ = std::fs::remove_dir(&staging);
            if changed {
                if let Err(e) = self.save().and_then(|_| self.save_launcher_profiles()) {
                    error!("Could not restore profiles: {e}");
                }
            }
            return Err(err);
        }
        if let Err(e) = remove_dir_all(&staging) {
            warn!("Failed to clean up {}: {e}", staging.display());
        }
        Ok(())
    }

    pub fn edit(&mut self, index: u32, mut version: MCInstallation) -> Result<(), LauncherError> {
        let old = self.i_entry(index)?;
        if old.instance_id.is_some() != version.instance_id.is_some() {
            return Err(LauncherError::Mod(
                "Cannot change the default instance identity".into(),
            ));
        }
        version.version = old.version.clone();
        version.loader_profile.clone_from(&old.loader_profile);
        version.separated |= version.instance_id.is_some();
        if !self.active(index) {
            return Err(LauncherError::OutOfRange);
        }
        self.i_replace(index, version)
    }

    fn i_replace(&mut self, index: u32, version: MCInstallation) -> Result<(), LauncherError> {
        let old = self.i_entry(index)?;
        let renamed = old.id() != version.id();
        let mut moved = None;
        if renamed {
            if self.i_occupied(&version.version, version.id(), Some(index))? {
                return Err(LauncherError::FileAlreadyExists);
            }
            let from = i_instance_path(&self.config.path, &old.version, old.id())?;
            let to = i_instance_path(&self.config.path, &version.version, version.id())?;
            // Older entries can have no data directory until their first launch.
            if exists(&from)? {
                if !from.is_dir() {
                    return Err(LauncherError::GameConfigError);
                }
                std::fs::rename(&from, &to)?;
                moved = Some((from, to));
            }
        }
        let previous = self.version_list.clone();
        let current = self.current_index;
        let icon_candidates: Vec<String> = old
            .icon
            .iter()
            .filter(|old_icon| version.icon.as_ref() != Some(*old_icon))
            .cloned()
            .collect();
        self.version_list[index as usize] = version;
        // Rebase while parent indices still match the old list.
        self.i_rebase(&previous);
        if renamed {
            let selected = self.get(current).key();
            self.version_list.sort_by_cached_key(MCInstallation::key);
            self.current_index = self.version_list.partition_point(|v| v.key() < selected) as u32;
        }
        self.i_restore_active();
        if let Err(err) = self.save().and_then(|_| self.save_launcher_profiles()) {
            self.version_list = previous;
            self.current_index = current;
            if let Some((from, to)) = moved {
                std::fs::rename(to, from)?;
            }
            if let Err(rollback) = self.save() {
                error!("Could not restore versions.json: {rollback}");
            }
            return Err(err);
        }
        self.i_cleanup_orphan_icons(icon_candidates);
        Ok(())
    }

    pub fn get(&self, index: u32) -> &MCInstallation {
        &self.version_list[index as usize]
    }

    pub fn get_config(&self) -> &ConfigMC {
        &self.config
    }

    pub fn get_version_list(&self) -> &Vec<MCInstallation> {
        &self.version_list
    }

    pub fn contains(&self, version: &str) -> bool {
        self.version_list.iter().any(|v| v.version == version)
    }

    /// 按 Java 列表变更的索引映射（旧索引 -> 新索引）更新各版本的 java_index。
    /// 引用的 Java 已被删除时置为 None；有变化时写回 versions.json。
    pub fn remap_java_indices(&mut self, index_map: &[Option<u32>]) -> Result<(), LauncherError> {
        let mut changed = false;
        for installation in &mut self.version_list {
            if let Some(index) = installation.java_index {
                let mapped = index_map.get(index as usize).copied().flatten();
                if mapped != installation.java_index {
                    installation.java_index = mapped;
                    changed = true;
                }
            }
        }
        if changed {
            self.save()?;
        }
        Ok(())
    }

    pub fn get_current_index(&self) -> u32 {
        self.current_index
    }

    fn i_rebase(&mut self, previous: &[MCInstallation]) {
        let (parents, children): (Vec<_>, Vec<_>) = self
            .version_list
            .iter_mut()
            .enumerate()
            .partition(|(_, v)| v.instance_id.is_none());
        let parents: HashMap<_, _> = parents
            .into_iter()
            .map(|(i, v)| (v.version.clone(), (&previous[i], v)))
            .collect();
        for (_, child) in children {
            if let Some((old, parent)) = parents.get(&child.version) {
                i_inherit(child, parent, Some(old), None);
            }
        }
    }

    pub fn set_config(&mut self, config: ConfigMC) {
        let previous = self.version_list.clone();
        // 未自定义的配置项跟随 config.json 的默认值（与保存时的省略规则一致）
        let old = &self.config;
        for version in self
            .version_list
            .iter_mut()
            .filter(|v| v.instance_id.is_none())
        {
            if version.height == old.height {
                version.height = config.height;
            }
            if version.width == old.width {
                version.width = config.width;
            }
            if version.xms == old.xms {
                version.xms = config.xms.clone();
            }
            if version.xmx == old.xmx {
                version.xmx = config.xmx.clone();
            }
            if version.wrapper == old.wrapper {
                version.wrapper = config.wrapper.clone();
            }
        }
        self.i_rebase(&previous);
        self.config = config
    }

    /// 切换游戏目录后重新扫描版本列表；不主动写回删除项，避免编辑路径中途清空 `versions.json`
    pub fn reload_path(&mut self, config: ConfigMC) -> Result<(), LauncherError> {
        let (version_list, current_index, _cleaned) = VersionManager::i_load(config.clone())?;
        self.config = config;
        self.version_list = version_list;
        self.current_index = current_index;
        self.i_restore_active();
        Ok(())
    }

    /// 为所有版本解析最佳 Java 索引。对每个版本，根据其 MC 版本 JSON 中的 javaVersion 要求，
    /// 在 Java 列表中查找最佳兼容版本。仅在首次加载或 Java 列表变更时调用。
    /// 如果找不到兼容版本，java_index 设为 None（未选择）。
    pub fn resolve_java_indices(&mut self, java_manager: &crate::java::JavaManager) {
        let previous = self.version_list.clone();
        for installation in self
            .version_list
            .iter_mut()
            .filter(|v| v.instance_id.is_none())
        {
            // 如果已经设置了 java_index，跳过
            if installation.java_index.is_some() {
                continue;
            }

            // Read the MC version JSON to get javaVersion requirement
            let json_path = self
                .config
                .path
                .join("versions")
                .join(installation.profile())
                .join(format!("{}.json", installation.profile()));
            let min_java = i_min_java(&json_path, 4);

            installation.java_index = java_manager.find_best_java_index(min_java.as_ref());
        }
        self.i_rebase(&previous);
    }

    /// 加载版本列表：读取 versions.json 并与 .minecraft 核对（缺版本 json 的项会被删除，第三个
    /// 返回值表示是否有过删除），再加入 .minecraft 中未列出的版本。
    ///
    /// 配置项缺省、为 null 或留空（0/空串/空列表）时使用 config 中的默认值。
    fn i_load(config: ConfigMC) -> Result<(Vec<MCInstallation>, u32, bool), LauncherError> {
        let mut version_name_set = HashSet::new();
        let mut child_nodes = HashMap::new();
        let mut version_list = Vec::new();
        let mut current_name = None;
        let mut index = 0usize;
        let mut cleaned = false;
        let dir = config.path.join("versions");

        if !exists(&dir)? {
            // 空目录
            warn!("{} is empty.", dir.display());
            return Ok((Vec::new(), 0, false));
        }

        if exists("versions.json")? {
            let json =
                serde_json::from_str::<serde_json::Value>(&read_to_string("versions.json")?)?;

            index = json["current"].as_u64().unwrap_or(0) as usize;

            let empty = serde_json::Map::new();
            let versions = json["versions"].as_object().unwrap_or(&empty);
            // 用旧文件中的键锚定选择；旧实例迁移时同步换成复合键。
            current_name = versions.keys().nth(index).cloned();

            for (name, node) in versions {
                // 旧配置中的 version 只是冗余字段，不能据此把物理版本改为实例。
                let instance_id = node
                    .get("instance_id")
                    .filter(|id| !id.is_null())
                    .map(|id| id.as_str().ok_or(LauncherError::GameConfigError))
                    .transpose()?;
                let physical = if instance_id.is_some() {
                    node["version"]
                        .as_str()
                        .ok_or(LauncherError::GameConfigError)?
                } else {
                    name.as_str()
                };
                if !MCInstallation::valid_id(physical) {
                    cleaned = true;
                    continue;
                }
                let path = i_profile_path(&config.path, physical);
                if !path.is_file() {
                    warn!(
                        "Invalid version {name}: {} not exists, removing it.",
                        path.display()
                    );
                    cleaned = true;
                    continue;
                }

                let empty_node = serde_json::Map::new();
                // null 等非对象值视为留空
                let node = node.as_object().unwrap_or(&empty_node);

                if let Some(id) = instance_id {
                    let key = format!("{physical}/{id}");
                    let target = i_instance_path(&config.path, physical, id)?;
                    if name == id {
                        // Legacy instances lived in a flat namespace. Never merge two directories.
                        let legacy = config.path.join("instances").join(id);
                        if legacy.is_symlink() {
                            return Err(LauncherError::GameConfigError);
                        }
                        if exists(&legacy)? {
                            if !legacy.is_dir()
                                || exists(&target)?
                                || id.eq_ignore_ascii_case(physical)
                            {
                                return Err(LauncherError::Mod(format!(
                                    "Instance migration conflict: {key}"
                                )));
                            }
                            std::fs::create_dir_all(config.path.join("instances").join(physical))?;
                            std::fs::rename(legacy, target)?;
                        }
                        if current_name.as_ref() == Some(name) {
                            current_name = Some(key.clone());
                        }
                        cleaned = true;
                    } else if name != &key {
                        return Err(LauncherError::GameConfigError);
                    }
                    child_nodes.insert(key, node.clone());
                } else {
                    version_name_set.insert(name.to_ascii_lowercase());
                }
                let value = MCInstallation {
                    loader_profile: i_get_str(node, "loader_profile")?.filter(|id| {
                        MCInstallation::valid_id(id) && i_profile_path(&config.path, id).is_file()
                    }),
                    icon: i_get_str(node, "icon")?,
                    description: i_get_str(node, "description")?.unwrap_or_default(),
                    game_args: i_get_list(node, "game_args")?,
                    game_type: match i_get_str(node, "game_type")? {
                        Some(mc_type) => to_mc_type(&mc_type)?,
                        // Child type comes from the default after loading; installer profiles may omit it.
                        None if instance_id.is_some() => mc::MCType::Release,
                        None => i_type_from_json(&path)?,
                    },
                    height: i_get_u32(node, "height")?.unwrap_or(config.height),
                    java_index: i_get_index(node)?,
                    jvm_args: i_get_list(node, "jvm_args")?,
                    instance_id: instance_id.map(str::to_owned),
                    separated: instance_id.is_some() || i_get_bool(node, "separated")?,
                    version: physical.to_owned(),
                    width: i_get_u32(node, "width")?.unwrap_or(config.width),
                    wrapper: i_get_str(node, "wrapper")?.unwrap_or_else(|| config.wrapper.clone()),
                    xms: i_get_str(node, "xms")?.unwrap_or_else(|| config.xms.clone()),
                    xmx: i_get_str(node, "xmx")?.unwrap_or_else(|| config.xmx.clone()),
                };
                version_list.push(value);
            }
        }

        // Check .minecraft/versions to add other versions
        for version in list_dir(&dir)? {
            if !MCInstallation::valid_id(&version)
                || version_name_set.contains(&version.to_ascii_lowercase())
                || dir.join(&version).join(".cemcl-loader").is_file()
            {
                continue;
            }

            let path = i_profile_path(&config.path, &version);
            if !path.is_file() {
                error!("{} not exists.", path.display());
                continue;
            }

            let value = MCInstallation {
                instance_id: None,
                loader_profile: None,
                icon: None,
                description: String::new(),
                game_args: Vec::new(),
                height: config.height,
                java_index: None, // 未选择，等待用户配置
                jvm_args: Vec::new(),
                separated: false,
                game_type: i_type_from_json(&path)?,
                version,
                width: config.width,
                wrapper: config.wrapper.clone(),
                xms: config.xms.clone(),
                xmx: config.xmx.clone(),
            };

            version_list.push(value);
        }

        // 保持有序（add 也按此排序，current 索引依赖该顺序）
        version_list.sort_by_cached_key(MCInstallation::key);
        let mut ids = HashSet::new();
        for entry in &version_list {
            if !ids.insert(entry.key().to_ascii_lowercase()) {
                return Err(LauncherError::Mod(format!(
                    "Duplicate instance: {}",
                    entry.id()
                )));
            }
        }

        let parents: HashMap<_, _> = version_list
            .iter()
            .filter(|v| v.instance_id.is_none())
            .map(|v| (v.version.clone(), v.clone()))
            .collect();
        for child in &mut version_list {
            if child.instance_id.is_some() {
                let parent = parents
                    .get(&child.version)
                    .ok_or(LauncherError::GameConfigError)?;
                let node = child_nodes.get(&child.key());
                i_inherit(child, parent, None, node);
            }
        }
        let index =
            match current_name.and_then(|name| version_list.iter().position(|v| v.key() == name)) {
                Some(index) => index as u32,
                // 当前版本不存在时钳制到列表内
                None => index.min(version_list.len().saturating_sub(1)) as u32,
            };

        Ok((version_list, index, cleaned))
    }

    /// 保存（CEMCL格式）。与 config 默认值相同的配置项会省略，以继续跟随 config.json
    pub fn save(&self) -> Result<(), LauncherError> {
        let mut json = json!(
            {
                "current": self.current_index,
                "versions": {}
            }
        );

        for version in &self.version_list {
            serde_json::Map::insert(
                json["versions"]
                    .as_object_mut()
                    .ok_or(LauncherError::GameConfigError)?,
                version.key(),
                if version.instance_id.is_some() {
                    let parent = self
                        .i_default(&version.version)
                        .ok_or(LauncherError::GameConfigError)?;
                    i_child_node(version, &self.version_list[parent])
                } else {
                    to_json_value(version, &self.config)
                },
            );
        }

        write("versions.json", json.to_string())?;

        Ok(())
    }

    /// 保存（官方格式）
    pub fn save_launcher_profiles(&self) -> Result<(), LauncherError> {
        let mut json = json!({"profiles": {}});
        for (i, version) in self.version_list.iter().enumerate() {
            if !self.active(i as u32) {
                continue;
            }
            let mut node = serde_json::json!(
                {
                    "name": version.id(),
                    "type": "custom",
                    "lastVersionId": version.profile(),
                }
            );
            if version.separated {
                node["gameDir"] = std::path::absolute(version.game_dir(&self.config.path))?
                    .to_string_lossy()
                    .into_owned()
                    .into();
            }
            json["profiles"][version.key()] = node;
        }

        write(
            self.config.path.join("launcher_profiles.json"),
            json.to_string(),
        )?;
        Ok(())
    }

    pub fn set_current_index(&mut self, index: u32) -> Result<(), LauncherError> {
        if !self.active(index) {
            return Err(LauncherError::OutOfRange);
        }
        self.current_index = index;
        self.save()
    }

    /// 清理 `instance_icons/` 下已不再被任何版本/实例引用的自定义图标文件。
    fn i_cleanup_orphan_icons(&self, candidates: Vec<String>) {
        let icons_dir = Path::new("instance_icons");
        for candidate in candidates {
            if self
                .version_list
                .iter()
                .any(|v| v.icon.as_deref() == Some(candidate.as_str()))
            {
                continue;
            }
            let path = Path::new(&candidate);
            if path.parent() == Some(icons_dir)
                && let Ok(meta) = std::fs::symlink_metadata(path)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// 校验并复制自定义实例图标到 `icons_dir`（支持 png/jpg/jpeg/webp/svg，上限 4 MiB），返回保存路径。
pub fn import_instance_icon(source: &Path, icons_dir: &Path) -> Result<String, LauncherError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let meta = std::fs::symlink_metadata(source)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(LauncherError::Mod(format!(
            "Instance icon must be a regular file: {}",
            source.display()
        )));
    }
    if meta.len() > MAX_ICON_BYTES {
        return Err(LauncherError::Mod(format!(
            "Instance icon exceeds 4 MiB limit: {}",
            source.display()
        )));
    }
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "svg"))
        .ok_or_else(|| {
            LauncherError::Mod(format!(
                "Unsupported instance icon format: {}",
                source.display()
            ))
        })?;
    std::fs::create_dir_all(icons_dir)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for _ in 0..16 {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dest = icons_dir.join(format!("icon-{nanos}-{seq}.{ext}"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(mut out) => {
                let mut input = File::open(source)?;
                if let Err(err) = std::io::copy(&mut input, &mut out) {
                    drop(out);
                    let _ = std::fs::remove_file(&dest);
                    return Err(err.into());
                }
                return Ok(dest.to_string_lossy().into_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(LauncherError::FileAlreadyExists)
}

/// 递归复制实例目录，跳过软链接与 `.cemcl-*` 临时文件；复制默认实例根目录时额外跳过版本本体与 natives。
fn i_copy_instance_dir(
    src: &Path,
    dst: &Path,
    skip_version_files: bool,
    group: &str,
    is_root: bool,
) -> Result<(), LauncherError> {
    let jar_name = format!("{group}.jar");
    let json_name = format!("{group}.json");
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if name.starts_with(".cemcl-") {
            continue;
        }
        if skip_version_files
            && is_root
            && (name == jar_name
                || name == json_name
                || name == ".cemcl-loader"
                || name.starts_with("natives-"))
        {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let target = dst.join(&file_name);
        if meta.is_dir() {
            std::fs::create_dir_all(&target)?;
            i_copy_instance_dir(&path, &target, false, group, false)?;
        } else if meta.is_file() {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

// Children inherit fields absent on disk or equal to the previous default at runtime.
fn i_inherit(
    child: &mut MCInstallation,
    parent: &MCInstallation,
    old: Option<&MCInstallation>,
    node: Option<&serde_json::Map<String, serde_json::Value>>,
) {
    child.loader_profile.clone_from(&parent.loader_profile);
    child.game_type = parent.game_type.clone();
    if child.java_index.is_none() {
        child.java_index = parent.java_index;
    }
    macro_rules! inherit {
        ($($field:ident),*) => { $(
            if old.map_or_else(|| node.and_then(|n| n.get(stringify!($field))).is_none_or(serde_json::Value::is_null), |v| child.$field == v.$field) {
                child.$field.clone_from(&parent.$field);
            }
        )* };
    }
    inherit!(
        icon,
        description,
        game_args,
        jvm_args,
        height,
        width,
        java_index,
        wrapper,
        xms,
        xmx
    );
}

fn i_child_node(child: &MCInstallation, parent: &MCInstallation) -> serde_json::Value {
    let mut node = json!({"instance_id": child.id(), "version":child.version, "separated":true});
    macro_rules! save {
        ($($field:ident),*) => { $(
            if child.$field != parent.$field { node[stringify!($field)] = json!(child.$field); }
        )* };
    }
    save!(
        description,
        game_args,
        jvm_args,
        height,
        width,
        java_index,
        wrapper,
        xms,
        xmx
    );
    if child.icon != parent.icon {
        node["icon"] = json!(child.icon.as_deref().unwrap_or(""));
    }
    node
}

fn i_profile_path(root: &Path, version: &str) -> PathBuf {
    root.join("versions")
        .join(version)
        .join(format!("{version}.json"))
}

struct SaveMoves {
    global: PathBuf,
    created_global: bool,
    entries: Vec<(PathBuf, PathBuf)>,
}

fn i_free_save_path(saves: &Path, name: &std::ffi::OsStr) -> Result<PathBuf, LauncherError> {
    for n in 1..=u32::MAX {
        let mut candidate = name.to_os_string();
        if n > 1 {
            candidate.push(format!(" ({n})"));
        }
        let path = saves.join(candidate);
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
    }
    Err(LauncherError::FileAlreadyExists)
}

fn i_instance_path(root: &Path, group: &str, id: &str) -> Result<PathBuf, LauncherError> {
    let dir = root.join("instances");
    let parent = dir.join(group);
    let path = parent.join(id);
    if !MCInstallation::valid_id(group)
        || !MCInstallation::valid_id(id)
        || dir.is_symlink()
        || parent.is_symlink()
        || path.is_symlink()
    {
        return Err(LauncherError::Mod(format!("Unsafe instance path: {id}")));
    }
    Ok(path)
}

/// 将版本转换为 versions.json 中的节点
///
/// 与默认值相同的配置项会省略（缺省即跟随 config.json 的默认值）
fn to_json_value(version: &MCInstallation, config: &ConfigMC) -> serde_json::Value {
    let mut node = serde_json::Map::new();

    if let Some(id) = &version.loader_profile {
        node.insert("loader_profile".into(), id.clone().into());
    }
    if let Some(icon) = version.icon.as_deref().filter(|s| !s.is_empty()) {
        node.insert("icon".into(), icon.into());
    }
    node.insert("version".to_string(), version.version.clone().into());
    node.insert("game_type".to_string(), version.game_type.as_str().into());

    if !version.description.is_empty() {
        node.insert(
            "description".to_string(),
            version.description.clone().into(),
        );
    }
    if !version.game_args.is_empty() {
        node.insert("game_args".to_string(), version.game_args.clone().into());
    }
    if version.height != 0 && version.height != config.height {
        node.insert("height".to_string(), version.height.into());
    }
    if let Some(index) = version.java_index {
        node.insert("java_index".to_string(), index.into());
    }
    if !version.jvm_args.is_empty() {
        node.insert("jvm_args".to_string(), version.jvm_args.clone().into());
    }
    if version.separated {
        node.insert("separated".to_string(), true.into());
    }
    if version.width != 0 && version.width != config.width {
        node.insert("width".to_string(), version.width.into());
    }
    if !version.wrapper.is_empty() && version.wrapper != config.wrapper {
        node.insert("wrapper".to_string(), version.wrapper.clone().into());
    }
    if !version.xms.is_empty() && version.xms != config.xms {
        node.insert("xms".to_string(), version.xms.clone().into());
    }
    if !version.xmx.is_empty() && version.xmx != config.xmx {
        node.insert("xmx".to_string(), version.xmx.clone().into());
    }

    node.into()
}

/// 读取可留空的字符串配置项：缺省、null、空串返回 None
fn i_get_str(
    node: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Option<String>, LauncherError> {
    match node.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
        Some(serde_json::Value::String(_)) => Ok(None),
        Some(_) => Err(LauncherError::GameConfigError),
    }
}

/// 读取可留空的整数配置项：缺省、null、0 返回 None
fn i_get_u32(
    node: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Option<u32>, LauncherError> {
    match node.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => {
            let value = v.as_u64().ok_or(LauncherError::GameConfigError)?;
            Ok(if value == 0 { None } else { Some(value as u32) })
        }
    }
}

/// 读取可留空的列表配置项：缺省、null、空列表返回空列表
fn i_get_list(
    node: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Vec<String>, LauncherError> {
    match node.get(key) {
        None | Some(serde_json::Value::Null) => Ok(Vec::new()),
        Some(v) => v
            .as_array()
            .ok_or(LauncherError::GameConfigError)?
            .iter()
            .map(|arg| {
                arg.as_str()
                    .ok_or(LauncherError::GameConfigError)
                    .map(|s| s.to_string())
            })
            .collect(),
    }
}

/// 读取可留空的布尔配置项：缺省、null 返回 false
fn i_get_bool(
    node: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<bool, LauncherError> {
    match node.get(key) {
        None | Some(serde_json::Value::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or(LauncherError::GameConfigError),
    }
}

/// 读取 java 索引：缺省、null 返回 None（0 是合法索引）
fn i_get_index(
    node: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<u32>, LauncherError> {
    match node.get("java_index") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => Ok(Some(
            v.as_u64().ok_or(LauncherError::GameConfigError)? as u32
        )),
    }
}

#[derive(Deserialize)]
struct ProfileJavaField {
    #[serde(rename = "majorVersion")]
    major_version: Option<u64>,
}

#[derive(Deserialize)]
struct ProfileJavaMeta {
    #[serde(rename = "javaVersion")]
    java_version: Option<ProfileJavaField>,
    #[serde(rename = "inheritsFrom")]
    inherits_from: Option<String>,
}

#[derive(Deserialize)]
struct ProfileTypeMeta {
    #[serde(rename = "type")]
    version_type: Option<String>,
}

/// 读取版本要求的最低 Java 版本；mod loader 的 profile 通常不写 javaVersion，
/// 需要沿 `inheritsFrom` 找到原版 json 里的要求。
fn i_min_java(path: &Path, depth: u8) -> Option<::java::java_version::JavaVersion> {
    if depth == 0 {
        return None;
    }
    let file = File::open(path).ok()?;
    let meta: ProfileJavaMeta = serde_json::from_reader(BufReader::new(file)).ok()?;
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
    i_min_java(&parent_path, depth - 1)
}

/// 读取 .minecraft 版本 json 中的游戏类型
fn i_type_from_json(path: &Path) -> Result<mc::MCType, LauncherError> {
    let file = File::open(path)?;
    let meta: ProfileTypeMeta = serde_json::from_reader(BufReader::new(file))?;
    to_mc_type(
        meta.version_type
            .as_deref()
            .ok_or(LauncherError::GameConfigError)?,
    )
}

fn to_mc_type(s: &str) -> Result<mc::MCType, LauncherError> {
    match s {
        "release" => Ok(mc::MCType::Release),
        "snapshot" => Ok(mc::MCType::Snapshot),
        "old_alpha" => Ok(mc::MCType::OldAlpha),
        "old_beta" => Ok(mc::MCType::OldBeta),
        _ => Err(LauncherError::GameConfigError),
    }
}

pub fn frontend_mc_type(mc_type: mc::MCType) -> frontend::game::MCType {
    match mc_type {
        mc::MCType::OldAlpha => frontend::game::MCType::OldAlpha,
        mc::MCType::OldBeta => frontend::game::MCType::OldBeta,
        mc::MCType::Release => frontend::game::MCType::Release,
        mc::MCType::Snapshot => frontend::game::MCType::Snapshot,
    }
}

pub fn frontend_mc_info(version: MCInstallation) -> MCInfo {
    MCInfo {
        id: version.key(),
        instance_name: version.instance_id.clone(),
        profile: version.profile().to_owned(),
        loader: crate::resources::loader_from_id(version.profile())
            .unwrap_or_default()
            .into(),
        separated: version.separated,
        icon: version.icon.unwrap_or_default(),
        description: version.description,
        game_type: frontend_mc_type(version.game_type),
        version: version.version,
    }
}

pub fn frontend_mc_config(config: MCInstallation) -> frontend::game::MCConfig {
    frontend::game::MCConfig {
        icon: config.icon.unwrap_or_default(),
        description: config.description,
        game_args: config.game_args,
        height: config.height,
        java_index: config.java_index.map(|i| i as i32).unwrap_or(-1),
        jvm_args: config.jvm_args,
        separated: config.separated,
        width: config.width,
        wrapper: config.wrapper,
        xms: config.xms,
        xmx: config.xmx,
    }
}

pub fn frontend_mc_dl(version: MCDL) -> frontend::game::MCDL {
    frontend::game::MCDL {
        game_type: frontend_mc_type(version.game_type),
        url: version.url,
        version: version.version,
    }
}

pub fn frontend_fabric(fabric: mc::manifest::Fabric) -> frontend::game::Fabric {
    frontend::game::Fabric {
        loader_version: fabric.loader_version,
        intermediary_version: fabric.intermediary_version,
    }
}

pub fn frontend_forge(forge: mc::manifest::Forge) -> frontend::game::Forge {
    frontend::game::Forge {
        version: forge.version,
        branch: forge.branch,
        modified: forge.modified,
    }
}
