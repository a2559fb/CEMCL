//! Resources 页的纯逻辑：loader/版本识别与下载 URL 编码

use app::resources::{
    encode_path_segment, instance_info, loader_from_id, looks_like_mc_version,
    parse_curseforge_details, parse_modrinth_details,
};
use mc::{MCInstallation, MCType};
use std::{
    fs::{create_dir_all, remove_dir_all, write},
    path::PathBuf,
};

fn installation(version: &str, separated: bool) -> MCInstallation {
    MCInstallation {
        instance_id: None,
        loader_profile: None,
        icon: None,
        description: String::new(),
        game_args: Vec::new(),
        game_type: MCType::Release,
        height: 600,
        java_index: None,
        jvm_args: Vec::new(),
        separated,
        version: version.to_string(),
        width: 800,
        wrapper: String::new(),
        xms: String::from("1G"),
        xmx: String::from("2G"),
    }
}

fn temp_game_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cemcl-resources-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = remove_dir_all(&dir);
    create_dir_all(&dir).unwrap();
    dir
}

fn write_profile(game_path: &PathBuf, id: &str, json: &str) {
    let dir = game_path.join("versions").join(id);
    create_dir_all(&dir).unwrap();
    write(dir.join(format!("{id}.json")), json).unwrap();
}

#[test]
fn detects_loaders_from_profile_id() {
    assert_eq!(
        loader_from_id("fabric-loader-0.15.11-1.20.1"),
        Some("fabric")
    );
    assert_eq!(loader_from_id("1.20.1-forge-47.2.0"), Some("forge"));
    assert_eq!(loader_from_id("neoforge-21.1.2"), Some("neoforge"));
    assert_eq!(loader_from_id("quilt-loader-0.26.0-1.21.1"), Some("quilt"));
    assert_eq!(loader_from_id("1.20.1"), None);
}

#[test]
fn recognizes_only_release_versions() {
    assert!(looks_like_mc_version("1.20.1"));
    assert!(looks_like_mc_version("1.21"));
    assert!(!looks_like_mc_version("1.20.1-forge-47.2.0"));
    assert!(!looks_like_mc_version("24w14a"));
    assert!(!looks_like_mc_version(""));
}

#[test]
fn walks_inherits_from_for_base_version() {
    let game_path = temp_game_dir("inherit");
    write_profile(&game_path, "1.20.1", r#"{"id":"1.20.1"}"#);
    write_profile(
        &game_path,
        "fabric-loader-0.15.11-1.20.1",
        r#"{"id":"fabric-loader-0.15.11-1.20.1","inheritsFrom":"1.20.1"}"#,
    );

    let info = instance_info(
        &installation("fabric-loader-0.15.11-1.20.1", true),
        &game_path,
    );
    assert_eq!(info.mc_version.as_deref(), Some("1.20.1"));
    assert_eq!(info.loader.as_deref(), Some("fabric"));
    assert_eq!(
        info.game_dir,
        game_path
            .join("versions")
            .join("fabric-loader-0.15.11-1.20.1")
    );

    let mut custom = installation("fabric-loader-0.15.11-1.20.1", false);
    custom.instance_id = Some("world".into());
    let info = instance_info(&custom, &game_path);
    assert_eq!(info.mc_version.as_deref(), Some("1.20.1"));
    assert_eq!(info.loader.as_deref(), Some("fabric"));
    assert_eq!(
        info.game_dir,
        game_path.join("instances/fabric-loader-0.15.11-1.20.1/world")
    );

    let info = instance_info(&installation("1.20.1", false), &game_path);
    assert_eq!(info.mc_version.as_deref(), Some("1.20.1"));
    assert_eq!(info.loader, None);
    assert_eq!(info.game_dir, game_path);

    remove_dir_all(&game_path).unwrap();
}

#[test]
fn encodes_path_segments_for_file_cdn() {
    assert_eq!(
        encode_path_segment("Zaza Shaders.zip"),
        "Zaza%20Shaders.zip"
    );
    assert_eq!(
        encode_path_segment("sodium-fabric-0.5.11+mc1.20.1.jar"),
        "sodium-fabric-0.5.11%2Bmc1.20.1.jar"
    );
    assert_eq!(encode_path_segment("光影.zip"), "%E5%85%89%E5%BD%B1.zip");
}

#[test]
fn parses_modrinth_project_details() {
    let node = serde_json::json!({
        "title": "Fabric API",
        "description": "Core API",
        "body": "# Fabric API\n\n**Simple** [tools](https://example.com) ![logo](https://example.com/a.png)",
        "categories": ["library", "api"],
        "loaders": ["fabric", "quilt"],
        "downloads": 1_234_567,
        "updated": "2026-01-02T03:04:05Z",
        "license": { "id": "Apache-2.0", "name": "Apache License 2.0" },
        "slug": "fabric-api",
        "project_type": "mod"
    });

    let details = parse_modrinth_details(&node);
    assert_eq!(details.name, "Fabric API");
    assert_eq!(details.summary, "Core API");
    assert_eq!(details.description, "Fabric API\nSimple tools");
    assert_eq!(details.categories, "library, api");
    assert_eq!(details.loaders, "fabric, quilt");
    assert_eq!(details.downloads, "1.2M");
    assert_eq!(details.updated, "2026-01-02");
    assert_eq!(details.license, "Apache License 2.0");
    assert_eq!(details.url, "https://modrinth.com/mod/fabric-api");
}

#[test]
fn parses_curseforge_project_details() {
    let data = serde_json::json!({
        "name": "Just Enough Items",
        "summary": "View Items and Recipes",
        "downloadCount": 65_666_486,
        "dateModified": "2026-02-03T11:12:13.000Z",
        "categories": [{ "name": "Map and Information" }, { "name": "Fabric" }],
        "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/jei" }
    });

    let details = parse_curseforge_details(&data);
    assert_eq!(details.name, "Just Enough Items");
    assert_eq!(details.summary, "View Items and Recipes");
    assert_eq!(details.categories, "Map and Information, Fabric");
    assert_eq!(details.downloads, "65.7M");
    assert_eq!(details.updated, "2026-02-03");
    assert_eq!(
        details.url,
        "https://www.curseforge.com/minecraft/mc-mods/jei"
    );
    assert!(details.description.is_empty());
}
