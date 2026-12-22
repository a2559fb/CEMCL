//! The instance's mods directory is authoritative, including manually installed jars.
use crate::LauncherError;
use std::{fs, io::ErrorKind, path::Path};

pub(crate) fn jar(name: &str) -> Option<&str> {
    let jar = name.strip_suffix(".disabled").unwrap_or(name);
    let (_, ext) = jar.rsplit_once('.')?;
    ext.eq_ignore_ascii_case("jar").then_some(jar)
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

/// Refuse to follow a redirected mods directory when modifying another instance.
pub fn list(game_dir: &Path) -> Result<Vec<(String, bool)>, LauncherError> {
    let dir = game_dir.join("mods");
    match dir.symlink_metadata() {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(err) => return Err(err.into()),
        Ok(meta) if !meta.is_dir() => {
            return Err(LauncherError::Mod(format!(
                "Not a directory: {}",
                dir.display()
            )));
        }
        _ => {}
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some(base) = jar(&name) {
            let enabled = base == name;
            files.push((name, enabled));
        }
    }
    files.sort_unstable();
    Ok(files)
}

/// Only accept an exact file name returned by a fresh scan, not an arbitrary UI path.
pub fn change(game_dir: &Path, file: &str, delete: bool) -> Result<(), LauncherError> {
    let (_, enabled) = list(game_dir)?
        .into_iter()
        .find(|(name, _)| name == file)
        .ok_or(LauncherError::FileNotFound)?;
    let dir = game_dir.join("mods");
    let source = dir.join(file);
    if delete {
        fs::remove_file(source)?;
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
    publish(&source, &target)?;
    if let Err(err) = fs::remove_file(source) {
        let _ = fs::remove_file(target);
        return Err(err.into());
    }
    Ok(())
}
