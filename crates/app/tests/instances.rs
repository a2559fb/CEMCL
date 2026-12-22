use app::{
    mods,
    version::{ConfigMC, VersionManager},
};
use serde_json::json;
use std::{env, fs, path::PathBuf};

struct Restore(PathBuf);
impl Drop for Restore {
    fn drop(&mut self) {
        env::set_current_dir(&self.0).unwrap();
    }
}

fn find(manager: &VersionManager, id: &str) -> u32 {
    manager
        .get_version_list()
        .iter()
        .position(|v| v.id() == id)
        .unwrap() as u32
}

// This integration binary is dedicated to versions.json and has only one cwd-changing test.
#[test]
fn instances_share_profiles_but_not_settings_mods_or_saves() {
    let temp = tempfile::tempdir().unwrap();
    let _restore = Restore(env::current_dir().unwrap());
    env::set_current_dir(temp.path()).unwrap();
    let config = ConfigMC {
        path: temp.path().join("mc"),
        ..Default::default()
    };
    let root = &config.path;
    for (id, parent) in [
        ("1.21", None),
        ("1.20", None),
        ("fabric-old", Some("1.21")),
        ("fabric-new", Some("1.21")),
        ("fabric-other", Some("1.20")),
        ("forge-new", Some("1.21")),
    ] {
        let dir = root.join("versions").join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{id}.json")),
            json!({"id": id, "type":"release", "inheritsFrom":parent, "mainClass":"Main"})
                .to_string(),
        )
        .unwrap();
    }
    let mut m = VersionManager::new(config.clone()).unwrap();
    m.set_current_index(find(&m, "fabric-old")).unwrap();
    let default = find(&m, "fabric-old");
    assert!(m.create_instance(default, "A").is_err());
    let mut base = m.get(default).clone();
    base.separated = true;
    base.xmx = "6G".into();
    m.edit(default, base).unwrap();
    for id in ["A", "B"] {
        m.create_instance(find(&m, "fabric-old"), id).unwrap();
        assert_eq!(m.get(m.get_current_index()).id(), "fabric-old");
    }
    for bad in [
        "",
        "A",
        "a",
        "默认",
        "Default",
        "../escape",
        "a/b",
        "..",
        "CON",
        "a\\b",
    ] {
        assert!(
            m.create_instance(find(&m, "fabric-old"), bad).is_err(),
            "{bad}"
        );
    }
    let a = find(&m, "A");
    let mut game = m.get(a).clone();
    game.width = 1234;
    game.java_index = Some(0);
    game.separated = false;
    let dir = game.game_dir(root);
    assert_eq!(dir, root.join("instances/fabric-old/A"));
    fs::create_dir(dir.join("mods")).unwrap();
    fs::write(dir.join("mods/a.jar"), b"a").unwrap();
    fs::write(dir.join("world"), b"save").unwrap();
    m.edit(a, game).unwrap();
    m.set_current_index(a).unwrap();
    let default = find(&m, "fabric-old");
    assert!(m.switch_loader(a, "fabric-new").is_err());
    for bad in ["fabric-other", "forge-new", "1.21", "B", "missing"] {
        assert!(m.switch_loader(default, bad).is_err());
    }
    let mut base = m.get(default).clone();
    base.separated = false;
    base.width = 1024;
    base.xmx = "8G".into();
    m.edit(default, base.clone()).unwrap();
    assert_eq!(m.get_current_index(), default);
    assert!(!m.active(a));
    assert!(m.set_current_index(a).is_err());
    assert_eq!(m.get(a).xmx, "8G");
    assert_eq!(m.get(a).width, 1234);
    let mut m = VersionManager::new(config.clone()).unwrap();
    assert!(!m.active(a));
    m.switch_loader(default, "fabric-new").unwrap();
    base.separated = true;
    m.edit(default, base).unwrap();
    assert!(m.active(a));
    m.set_current_index(a).unwrap();
    let mut m = VersionManager::new(config.clone()).unwrap();
    let a = m.get_current_index();
    let game = m.get(a);
    assert_eq!(game.id(), "A");
    assert!(game.separated);
    assert_eq!(game.version, "fabric-old");
    assert_eq!(game.profile(), "fabric-new");
    assert_eq!(game.xmx, "8G");
    assert_eq!(game.width, 1234);
    assert_eq!(game.java_index, Some(0));
    assert_eq!(
        fs::read(game.game_dir(root).join("world")).unwrap(),
        b"save"
    );
    assert_eq!(mods::list(&dir).unwrap(), [("a.jar".into(), true)]);
    let other = m.get(find(&m, "B"));
    assert_eq!(other.version, "fabric-old");
    assert_eq!(other.width, 1024);
    assert_eq!(other.profile(), "fabric-new");
    assert_eq!(m.get(default).profile(), "fabric-new");
    assert!(mods::list(&other.game_dir(root)).unwrap().is_empty());
    let profiles: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("launcher_profiles.json")).unwrap()).unwrap();
    assert_eq!(
        profiles["profiles"]["fabric-old/A"]["lastVersionId"],
        "fabric-new"
    );
    assert_eq!(
        profiles["profiles"]["fabric-old/A"]["gameDir"],
        dir.to_str().unwrap()
    );
    assert!(m.del(find(&m, "fabric-new")).is_err());
    assert!(m.del_version("fabric-new").is_err());
    assert!(m.del_version("1.21").is_err());
    assert!(m.del_version("fabric-old/A").is_err());
    assert!(dir.join("world").is_file());
    // Simulate an installer writing a new profile which was not a standalone game.
    let fresh = root.join("versions/fabric-fresh");
    fs::create_dir(&fresh).unwrap();
    fs::write(
        fresh.join("fabric-fresh.json"),
        json!({"id":"fabric-fresh", "mainClass":"Main", "inheritsFrom":"1.21", "libraries":[]})
            .to_string(),
    )
    .unwrap();
    m.switch_loader(default, "fabric-fresh").unwrap();
    let mut m = VersionManager::new(config.clone()).unwrap();
    assert!(!m.contains("fabric-fresh"));
    for id in ["A", "B", "fabric-old"] {
        assert_eq!(m.get(find(&m, id)).profile(), "fabric-fresh");
    }
    assert_eq!(m.get(find(&m, "fabric-new")).profile(), "fabric-new");
    assert!(m.switch_loader(default, "missing").is_err());
    assert_eq!(m.get(a).profile(), "fabric-fresh");
    m.switch_loader(default, "fabric-old").unwrap();
    assert_eq!(m.get(a).profile(), "fabric-old");
    let mut invalid = m.get(default).clone();
    invalid.instance_id = Some("Not a default".into());
    assert!(m.edit(default, invalid).is_err());
    for id in ["", "B", "b", "../escape"] {
        let mut rename = m.get(a).clone();
        rename.instance_id = Some(id.into());
        assert!(m.edit(a, rename).is_err());
        assert_eq!(m.get(a).id(), "A");
        assert!(dir.join("world").is_file());
    }
    let mut renamed = m.get(a).clone();
    renamed.instance_id = Some("Z survival".into());
    renamed.description = "new settings".into();
    let profile_file = root.join("launcher_profiles.json");
    fs::remove_file(&profile_file).unwrap();
    fs::create_dir(&profile_file).unwrap();
    assert!(m.edit(a, renamed.clone()).is_err());
    assert_eq!(m.get(m.get_current_index()).id(), "A");
    assert!(dir.join("world").is_file());
    fs::remove_dir(&profile_file).unwrap();
    m.edit(a, renamed).unwrap();
    assert!(!dir.exists());
    let mut m = VersionManager::new(config.clone()).unwrap();
    let renamed = m.get(m.get_current_index());
    assert_eq!(renamed.id(), "Z survival");
    assert_eq!(renamed.description, "new settings");
    let moved = renamed.game_dir(root);
    assert_eq!(fs::read(moved.join("world")).unwrap(), b"save");
    assert_eq!(fs::read(moved.join("mods/a.jar")).unwrap(), b"a");
    let profiles: serde_json::Value =
        serde_json::from_slice(&fs::read(&profile_file).unwrap()).unwrap();
    assert!(profiles["profiles"].get("fabric-old/A").is_none());
    assert_eq!(
        profiles["profiles"]["fabric-old/Z survival"]["gameDir"],
        moved.to_str().unwrap()
    );
    fs::create_dir(root.join("instances/fabric-old/Instance 1")).unwrap();
    m.add_auto_instance(find(&m, "fabric-old"), "Instance {n}")
        .unwrap();
    assert_eq!(m.get(m.get_current_index()).id(), "Instance 2");
    let other = find(&m, "1.21");
    let mut base = m.get(other).clone();
    base.separated = true;
    m.edit(other, base).unwrap();
    m.create_instance(other, "Z survival").unwrap();
    m.add_auto_instance(other, "Instance {n}").unwrap();
    assert_eq!(m.get(m.get_current_index()).key(), "1.21/Instance 1");
    let mut m = VersionManager::new(config.clone()).unwrap();
    assert_eq!(m.get(m.get_current_index()).key(), "1.21/Instance 1");
    assert_eq!(m.get(find(&m, "Z survival")).version, "1.21");
    m.del(find(&m, "Z survival")).unwrap();
    assert_eq!(fs::read(moved.join("world")).unwrap(), b"save");
    let saves = root.join("saves");
    fs::create_dir_all(saves.join("Single World")).unwrap();
    fs::write(saves.join("Single World/level.dat"), b"existing").unwrap();
    fs::create_dir_all(moved.join("saves/Single World")).unwrap();
    fs::write(moved.join("saves/Single World/level.dat"), b"private").unwrap();
    fs::write(&profile_file, "{\"profiles\":{}}").unwrap();
    m.del(find(&m, "Z survival")).unwrap();
    assert!(!moved.exists());
    assert_eq!(
        fs::read(saves.join("Single World/level.dat")).unwrap(),
        b"existing"
    );
    assert_eq!(
        fs::read(saves.join("Single World (2)/level.dat")).unwrap(),
        b"private"
    );
    assert!(root.join("versions/fabric-new/fabric-new.json").is_file());
    let b = root.join("instances/fabric-old/B");
    fs::rename(&b, root.join("instances/B")).unwrap();
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read("versions.json").unwrap()).unwrap();
    let entries = saved["versions"].as_object_mut().unwrap();
    let child = entries.remove("fabric-old/B").unwrap();
    entries.insert("B".into(), child);
    saved["current"] = json!(entries.keys().position(|k| k == "B").unwrap());
    fs::write("versions.json", saved.to_string()).unwrap();
    let migrated = VersionManager::new(config.clone()).unwrap();
    assert_eq!(
        migrated.get(migrated.get_current_index()).key(),
        "fabric-old/B"
    );
    assert!(b.is_dir());
    let mut m = migrated;
    let default = find(&m, "fabric-old");
    assert!(m.del(default).is_err());
    assert!(m.del(find(&m, "forge-new")).is_err());
    let mut base = m.get(default).clone();
    base.separated = false;
    m.edit(default, base).unwrap();
    assert!(!m.active(find(&m, "B")));
    fs::write(root.join("shared-save"), b"shared").unwrap();
    let saves = root.join("saves");
    let make_save = |dir: &std::path::Path, name: &str, mark: &[u8]| {
        let dir = dir.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("level.dat"), mark).unwrap();
    };
    make_save(&saves, "Shared World", b"existing");
    let default_saves = root.join("versions/fabric-old/saves");
    make_save(&default_saves, "Default World", b"default");
    make_save(&default_saves, "Shared World", b"default");
    let child_saves = b.join("saves");
    make_save(&child_saves, "Child World", b"child");
    make_save(&child_saves, "Shared World", b"child");
    let profiles = root.join("launcher_profiles.json");
    fs::remove_file(&profiles).unwrap();
    fs::create_dir(&profiles).unwrap();
    assert!(m.del_version("fabric-old").is_err());
    assert!(root.join("versions/fabric-old/fabric-old.json").is_file());
    assert_eq!(
        fs::read(default_saves.join("Default World/level.dat")).unwrap(),
        b"default"
    );
    assert_eq!(
        fs::read(default_saves.join("Shared World/level.dat")).unwrap(),
        b"default"
    );
    assert_eq!(
        fs::read(child_saves.join("Child World/level.dat")).unwrap(),
        b"child"
    );
    assert_eq!(
        fs::read(child_saves.join("Shared World/level.dat")).unwrap(),
        b"child"
    );
    assert_eq!(
        fs::read(saves.join("Shared World/level.dat")).unwrap(),
        b"existing"
    );
    for name in [
        "Shared World (2)",
        "Shared World (3)",
        "Default World",
        "Child World",
    ] {
        assert!(!saves.join(name).exists(), "{name}");
    }
    fs::remove_dir(&profiles).unwrap();
    m.del_version("fabric-old").unwrap();
    assert!(!b.exists());
    assert!(!root.join("instances/fabric-old/Instance 2").exists());
    assert!(!root.join("versions/fabric-old").exists());
    assert!(root.join("instances/1.21/Instance 1").is_dir());
    assert_eq!(fs::read(root.join("shared-save")).unwrap(), b"shared");
    assert_eq!(
        fs::read(saves.join("Shared World/level.dat")).unwrap(),
        b"existing"
    );
    assert_eq!(
        fs::read(saves.join("Shared World (2)/level.dat")).unwrap(),
        b"default"
    );
    assert_eq!(
        fs::read(saves.join("Shared World (3)/level.dat")).unwrap(),
        b"child"
    );
    assert_eq!(
        fs::read(saves.join("Default World/level.dat")).unwrap(),
        b"default"
    );
    assert_eq!(
        fs::read(saves.join("Child World/level.dat")).unwrap(),
        b"child"
    );
    let m = VersionManager::new(config.clone()).unwrap();
    assert!(!m.contains("fabric-old"));
    assert!(m.active(m.get_current_index()));
    assert!(m.contains("1.21"));
}
