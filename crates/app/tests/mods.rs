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

#[test]
fn manage_shaderpacks_and_resourcepacks_files_and_dirs() {
    use app::mods::{change_content, list_content};
    use frontend::game::ContentKind;

    for (kind, subdir) in [
        (ContentKind::Shaderpacks, "shaderpacks"),
        (ContentKind::Resourcepacks, "resourcepacks"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let game = root.path();
        assert!(list_content(game, kind).unwrap().is_empty());

        let dir = game.join(subdir);
        fs::create_dir_all(dir.join("pack")).unwrap();
        fs::write(dir.join("pack/pack.mcmeta"), "{}").unwrap();
        fs::create_dir_all(dir.join(".cemcl-tmp")).unwrap();
        fs::write(dir.join("alpha.zip"), "zip-a").unwrap();
        fs::write(dir.join("beta.zip.disabled"), "zip-b").unwrap();
        fs::write(dir.join("notes.txt"), "ignore").unwrap();
        fs::write(game.join("outside.zip"), "secret").unwrap();

        #[cfg(unix)]
        {
            fs::write(game.join("sym-target.zip"), "sym").unwrap();
            std::os::unix::fs::symlink(game.join("sym-target.zip"), dir.join("link.zip")).unwrap();
        }

        assert_eq!(
            list_content(game, kind).unwrap(),
            vec![
                ("alpha.zip".into(), true),
                ("beta.zip.disabled".into(), false),
                ("pack".into(), true),
            ]
        );

        for invalid in [
            "../outside.zip",
            "notes.txt",
            ".cemcl-tmp",
            "missing.zip",
            "link.zip",
        ] {
            assert!(change_content(game, kind, invalid, true).is_err());
        }

        // Toggle zip file off and on
        change_content(game, kind, "alpha.zip", false).unwrap();
        assert!(dir.join("alpha.zip.disabled").is_file());
        assert!(!dir.join("alpha.zip").exists());
        change_content(game, kind, "alpha.zip.disabled", false).unwrap();
        assert!(dir.join("alpha.zip").is_file());

        // Non-overwriting zip toggle failure
        fs::write(dir.join("beta.zip"), "existing").unwrap();
        assert!(change_content(game, kind, "beta.zip.disabled", false).is_err());
        assert_eq!(fs::read(dir.join("beta.zip")).unwrap(), b"existing");
        assert!(dir.join("beta.zip.disabled").is_file());

        // Delete zip file
        change_content(game, kind, "beta.zip.disabled", true).unwrap();
        assert!(!dir.join("beta.zip.disabled").exists());

        // Toggle dir pack off and on
        change_content(game, kind, "pack", false).unwrap();
        assert!(dir.join("pack.disabled").is_dir());
        assert!(dir.join("pack.disabled/pack.mcmeta").is_file());
        // Non-overwriting dir toggle failure
        fs::create_dir_all(dir.join("pack")).unwrap();
        assert!(change_content(game, kind, "pack.disabled", false).is_err());
        fs::remove_dir_all(dir.join("pack")).unwrap();
        change_content(game, kind, "pack.disabled", false).unwrap();
        assert!(dir.join("pack").is_dir());

        // Delete dir pack
        change_content(game, kind, "pack", true).unwrap();
        assert!(!dir.join("pack").exists());
        assert!(game.join("outside.zip").exists());
    }
}
