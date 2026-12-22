use app::mods::{change, list};
use std::fs;

#[test]
fn scan_toggle_and_delete_only_regular_mod_files() {
    let root = tempfile::tempdir().unwrap();
    let game = root.path();
    assert!(list(game).unwrap().is_empty());
    let dir = game.join("mods");
    fs::create_dir_all(dir.join("folder.jar")).unwrap();
    for name in ["a.JAR", "b.jar.disabled", "config.json", "part.jar.tmp"] {
        fs::write(dir.join(name), name).unwrap();
    }
    fs::write(game.join("outside.jar"), "secret").unwrap();
    assert_eq!(
        list(game).unwrap(),
        [("a.JAR".into(), true), ("b.jar.disabled".into(), false)]
    );
    for file in ["../outside.jar", "config.json", "folder.jar", "missing.jar"] {
        assert!(change(game, file, true).is_err());
    }
    change(game, "a.JAR", false).unwrap();
    assert!(!dir.join("a.JAR").exists());
    assert_eq!(fs::read(dir.join("a.JAR.disabled")).unwrap(), b"a.JAR");
    change(game, "a.JAR.disabled", false).unwrap();
    fs::write(dir.join("b.jar"), "other").unwrap();
    assert!(change(game, "b.jar.disabled", false).is_err());
    assert_eq!(fs::read(dir.join("b.jar")).unwrap(), b"other");
    change(game, "b.jar.disabled", true).unwrap();
    assert!(!dir.join("b.jar.disabled").exists());
    assert!(game.join("outside.jar").exists());
}
