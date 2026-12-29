//! Instance content management: mods (.jar), shaderpacks & resourcepacks (.zip or directory).
use crate::LauncherError;
use frontend::game::ContentKind;
use std::{fs, io::ErrorKind, path::Path};

pub(crate) fn jar(name: &str) -> Option<&str> {
    let jar = name.strip_suffix(".disabled").unwrap_or(name);
    let (_, ext) = jar.rsplit_once('.')?;
    ext.eq_ignore_ascii_case("jar").then_some(jar)
}

fn zip_pack(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".disabled").unwrap_or(name);
    let (_, ext) = base.rsplit_once('.')?;
    ext.eq_ignore_ascii_case("zip").then_some(base)
}

fn content_dir_name(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Mods => "mods",
        ContentKind::Shaderpacks => "shaderpacks",
        ContentKind::Resourcepacks => "resourcepacks",
    }
}

/// Both paths must be on the same instance. Unlike rename on Unix, neither path
/// through this function replaces an existing file, even on volumes without hard links.
pub(crate) fn publish(source: &Path, target: &Path) -> std::io::Result<()> {
    match fs::hard_link(source, target) {
        Ok(()) => return Ok(()),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => return Err(err),
        Err(_) => (),
    }
    let mut input = fs::File::open(source)?;
    let mut output = fs::File::create_new(target)?;
    if let Err(err) = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all()) {
        drop(output);
        let _ = fs::remove_file(target);
        return Err(err);
    }
    Ok(())
}

/// Refuse to follow a redirected content directory when modifying another instance.
pub fn list_content(
    game_dir: &Path,
    kind: ContentKind,
) -> Result<Vec<(String, bool)>, LauncherError> {
    let dir = game_dir.join(content_dir_name(kind));
    match dir.symlink_metadata() {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(err) => return Err(err.into()),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(LauncherError::Mod(format!(
                "Not a directory: {}",
                dir.display()
            )));
        }
        _ => {}
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with(".cemcl-") {
            continue;
        }
        match kind {
            ContentKind::Mods => {
                if !file_type.is_file() {
                    continue;
                }
                if let Some(base) = jar(&name) {
                    let enabled = base == name;
                    items.push((name, enabled));
                }
            }
            ContentKind::Shaderpacks | ContentKind::Resourcepacks => {
                if file_type.is_file() {
                    if let Some(base) = zip_pack(&name) {
                        let enabled = base == name;
                        items.push((name, enabled));
                    }
                } else if file_type.is_dir() {
                    let enabled = !name.ends_with(".disabled");
                    items.push((name, enabled));
                }
            }
        }
    }
    items.sort_unstable();
    Ok(items)
}

/// Only accept an exact name returned by a fresh scan, not an arbitrary UI path.
pub fn change_content(
    game_dir: &Path,
    kind: ContentKind,
    file: &str,
    delete: bool,
) -> Result<(), LauncherError> {
    let (_, enabled) = list_content(game_dir, kind)?
        .into_iter()
        .find(|(name, _)| name == file)
        .ok_or(LauncherError::FileNotFound)?;
    let dir = game_dir.join(content_dir_name(kind));
    let source = dir.join(file);
    let meta = fs::symlink_metadata(&source)?;
    if meta.file_type().is_symlink() {
        return Err(LauncherError::Mod(format!(
            "Refusing to modify symlink: {file}"
        )));
    }
    let is_dir = meta.is_dir();
    if delete {
        if is_dir {
            fs::remove_dir_all(source)?;
        } else {
            fs::remove_file(source)?;
        }
        return Ok(());
    }
    let target = if enabled {
        dir.join(format!("{file}.disabled"))
    } else {
        dir.join(
            file.strip_suffix(".disabled")
                .ok_or(LauncherError::FileNotFound)?,
        )
    };
    if is_dir {
        match fs::symlink_metadata(&target) {
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
            Ok(_) => return Err(LauncherError::FileAlreadyExists),
        }
        fs::rename(source, target)?;
        return Ok(());
    }
    publish(&source, &target)?;
    if let Err(err) = fs::remove_file(source) {
        let _ = fs::remove_file(target);
        return Err(err.into());
    }
    Ok(())
}

/// 兼容旧入口：管理 `mods` 目录中的 `.jar` 文件。
pub fn list(game_dir: &Path) -> Result<Vec<(String, bool)>, LauncherError> {
    list_content(game_dir, ContentKind::Mods)
}

/// 兼容旧入口：切换或删除 `mods` 目录中的 `.jar` 文件。
pub fn change(game_dir: &Path, file: &str, delete: bool) -> Result<(), LauncherError> {
    change_content(game_dir, ContentKind::Mods, file, delete)
}
