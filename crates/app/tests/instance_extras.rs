use app::resolve_instance_folder;
use app::version::{ConfigMC, VersionManager, import_instance_icon};
use frontend::game::InstanceFolder;
use std::{
    fs,
    path::{Path, PathBuf},
};

struct CwdGuard(PathBuf);

impl CwdGuard {
    fn enter(dir: &Path) -> Self {
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        Self(prev)
    }
}

impl Drop for CwdGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.0);
    }
}

fn write_file(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn resolve_instance_folder_maps_all_variants() {
    let root = Path::new("/example/game");
    assert_eq!(resolve_instance_folder(root, InstanceFolder::GameDir), root);
    assert_eq!(
        resolve_instance_folder(root, InstanceFolder::Mods),
        root.join("mods")
    );
    assert_eq!(
        resolve_instance_folder(root, InstanceFolder::Shaderpacks),
        root.join("shaderpacks")
    );
    assert_eq!(
        resolve_instance_folder(root, InstanceFolder::Resourcepacks),
        root.join("resourcepacks")
    );
    assert_eq!(
        resolve_instance_folder(root, InstanceFolder::Logs),
        root.join("logs")
    );
    assert_eq!(
        resolve_instance_folder(root, InstanceFolder::CrashReports),
        root.join("crash-reports")
    );
}

#[test]
fn import_icon_validates_extension_size_and_symlink() {
    let root = tempfile::tempdir().unwrap();
    let icons_dir = root.path().join("instance_icons");

    let png = root.path().join("icon.PNG");
    fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
    let imported_png = import_instance_icon(&png, &icons_dir).unwrap();
    assert!(Path::new(&imported_png).is_file());
    assert!(imported_png.ends_with(".png"));

    let svg = root.path().join("badge.svg");
    fs::write(&svg, b"<svg/>").unwrap();
    let imported_svg = import_instance_icon(&svg, &icons_dir).unwrap();
    assert!(Path::new(&imported_svg).is_file());
    assert!(imported_svg.ends_with(".svg"));

    let exe = root.path().join("bad.exe");
    fs::write(&exe, b"MZ").unwrap();
    assert!(import_instance_icon(&exe, &icons_dir).is_err());

    let big = root.path().join("huge.png");
    let big_file = fs::File::create(&big).unwrap();
    big_file.set_len(4 * 1024 * 1024 + 1).unwrap();
    assert!(import_instance_icon(&big, &icons_dir).is_err());

    #[cfg(unix)]
    {
        let link = root.path().join("link.png");
        std::os::unix::fs::symlink(&png, &link).unwrap();
        assert!(import_instance_icon(&link, &icons_dir).is_err());
    }
}

#[test]
fn icon_persistence_inheritance_cleanup_and_duplicate_instance() {
    let root = tempfile::tempdir().unwrap();
    let _cwd = CwdGuard::enter(root.path());

    let mc_root = PathBuf::from(".minecraft");
    write_file(
        &mc_root.join("versions/1.21/1.21.json"),
        br#"{"type": "release"}"#,
    );
    write_file(&mc_root.join("versions/1.21/1.21.jar"), b"vanilla-jar");
    write_file(
        &mc_root.join("versions/1.21/natives-linux/lib.so"),
        b"native",
    );
    write_file(&mc_root.join("versions/1.21/.cemcl-temp"), b"tmp");
    write_file(&mc_root.join("versions/1.21/mods/a.jar"), b"mod-a");
    write_file(
        &mc_root.join("versions/1.21/saves/world1/level.dat"),
        b"save-data",
    );
    write_file(&mc_root.join("versions/1.21/options.txt"), b"fov:90");
    #[cfg(unix)]
    {
        write_file(&mc_root.join("external.txt"), b"outside");
        std::os::unix::fs::symlink(
            root.path().join(".minecraft/external.txt"),
            mc_root.join("versions/1.21/link.txt"),
        )
        .unwrap();
    }

    let config = ConfigMC {
        path: mc_root.clone(),
        ..Default::default()
    };
    let mut manager = VersionManager::new(config.clone()).unwrap();
    assert_eq!(manager.get_version_list().len(), 1);
    write_file(&mc_root.join("versions/1.21/.cemcl-loader"), b"");

    // Duplicating a non-isolated default instance must fail
    assert!(manager.duplicate_instance(0, "{} Copy {n}").is_err());

    // Set icon + enable isolation on default instance
    let src_icon = root.path().join("source.png");
    fs::write(&src_icon, b"\x89PNG-parent").unwrap();
    let parent_icon = import_instance_icon(&src_icon, Path::new("instance_icons")).unwrap();
    let mut parent = manager.get(0).clone();
    parent.separated = true;
    parent.icon = Some(parent_icon.clone());
    manager.edit(0, parent).unwrap();

    // Duplicate default instance (skips jar/json/.cemcl-loader/natives-*/.cemcl-*/symlinks)
    manager.duplicate_instance(0, "1.21 Copy {n}").unwrap();
    assert_eq!(manager.get_version_list().len(), 2);
    let dup_idx = manager
        .get_version_list()
        .iter()
        .position(|v| v.instance_id.as_deref() == Some("1.21 Copy 1"))
        .unwrap();
    let dup = manager.get(dup_idx as u32).clone();
    let dup_dir = dup.game_dir(&mc_root);
    assert_eq!(fs::read(dup_dir.join("mods/a.jar")).unwrap(), b"mod-a");
    assert_eq!(
        fs::read(dup_dir.join("saves/world1/level.dat")).unwrap(),
        b"save-data"
    );
    assert_eq!(fs::read(dup_dir.join("options.txt")).unwrap(), b"fov:90");
    assert!(!dup_dir.join("1.21.jar").exists());
    assert!(!dup_dir.join("1.21.json").exists());
    assert!(!dup_dir.join(".cemcl-loader").exists());
    assert!(!dup_dir.join("natives-linux").exists());
    assert!(!dup_dir.join(".cemcl-temp").exists());
    #[cfg(unix)]
    assert!(!dup_dir.join("link.txt").exists());

    // Duplicated icon must be an independent file
    let dup_icon = dup.icon.clone().unwrap();
    assert_ne!(dup_icon, parent_icon);
    assert!(Path::new(&dup_icon).is_file());
    assert!(Path::new(&parent_icon).is_file());

    // Duplicate the custom instance as well
    write_file(&dup_dir.join("mods/b.jar"), b"mod-b");
    manager
        .duplicate_instance(dup_idx as u32, "1.21 Copy {n}")
        .unwrap();
    let dup2_idx = manager
        .get_version_list()
        .iter()
        .position(|v| v.instance_id.as_deref() == Some("1.21 Copy 2"))
        .unwrap();
    let dup2 = manager.get(dup2_idx as u32).clone();
    let dup2_icon = dup2.icon.clone().unwrap();
    assert_ne!(dup2_icon, dup_icon);
    assert_eq!(
        fs::read(dup2.game_dir(&mc_root).join("mods/b.jar")).unwrap(),
        b"mod-b"
    );

    // Deleting dup2 removes dup2's icon without affecting dup or parent
    manager.del(dup2_idx as u32).unwrap();
    assert!(!Path::new(&dup2_icon).exists());
    assert!(Path::new(&dup_icon).is_file());
    assert!(Path::new(&parent_icon).is_file());

    // Clearing dup's icon explicitly stays None across reload even while parent has an icon
    let dup_idx = manager
        .get_version_list()
        .iter()
        .position(|v| v.instance_id.as_deref() == Some("1.21 Copy 1"))
        .unwrap();
    let mut cleared = manager.get(dup_idx as u32).clone();
    cleared.icon = None;
    manager.edit(dup_idx as u32, cleared).unwrap();
    assert!(!Path::new(&dup_icon).exists());
    let reloaded = VersionManager::new(config.clone()).unwrap();
    let dup_reloaded = reloaded
        .get_version_list()
        .iter()
        .find(|v| v.instance_id.as_deref() == Some("1.21 Copy 1"))
        .unwrap();
    assert_eq!(dup_reloaded.icon, None);

    // A child with missing/null icon inherits parent icon on load
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("versions.json").unwrap()).unwrap();
    assert_eq!(raw["versions"]["1.21/1.21 Copy 1"]["icon"], "");
    raw["versions"]["1.21/1.21 Copy 1"]
        .as_object_mut()
        .unwrap()
        .remove("icon");
    fs::write("versions.json", raw.to_string()).unwrap();
    let mut reloaded = VersionManager::new(config).unwrap();
    let dup_inherited = reloaded
        .get_version_list()
        .iter()
        .find(|v| v.instance_id.as_deref() == Some("1.21 Copy 1"))
        .unwrap();
    assert_eq!(dup_inherited.icon.as_deref(), Some(parent_icon.as_str()));

    // Deleting the entire version group cleans up parent_icon
    reloaded.del_version("1.21").unwrap();
    assert!(!Path::new(&parent_icon).exists());
    assert!(reloaded.get_version_list().is_empty());
}
