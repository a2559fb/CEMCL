//! Quilt/NeoForge 元数据解析、安装器任务与安装结果校验（全部离线）

use mc::download::{DownloadError, manifest};
use serde_json::{Value, json};
use std::path::PathBuf;

/// 建一个空的临时目录，返回路径
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cemcl-loader-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn quilt_profile(id: &str, mc: &str) -> Value {
    json!({
        "id": id,
        "inheritsFrom": mc,
        "mainClass": "org.quiltmc.loader.impl.launch.knot.KnotClient",
        "libraries": [{"name": "org.quiltmc:quilt-loader:0.27.1"}],
    })
}

/// Quilt 的 loader 列表保持服务端顺序（不能用字符串排序），并拒绝坏数据
#[test]
fn quilt_versions_are_parsed_in_server_order() {
    let data = json!([
        {"loader": {"version": "0.20.0-beta.9"}},
        {"loader": {"version": "0.17.0-beta.1"}},
        {"loader": {"version": "0.27.1"}},
    ]);
    assert_eq!(
        manifest::quilt_versions(&data).unwrap(),
        vec!["0.20.0-beta.9", "0.17.0-beta.1", "0.27.1"]
    );

    // 缺 loader.version 的条目不能静默丢弃，否则列表会与索引错位
    let bad = json!([{"loader": {}}]);
    assert!(matches!(
        manifest::quilt_versions(&bad),
        Err(DownloadError::DataInvalid)
    ));
    assert!(matches!(
        manifest::quilt_versions(&json!({})),
        Err(DownloadError::DataInvalid)
    ));
}

/// NeoForge 版本按原版版本映射到不同前缀，并按版本从新到旧返回
#[test]
fn neoforge_versions_are_filtered_by_minecraft_version() {
    let data = json!({
        "isSnapshot": false,
        "versions": [
            "1.19.2-43.2.0",
            "1.20.1-47.1.106",
            "20.2.86",
            "20.2.87",
            "21.1.1",
            "21.1.172",
            "26.1.0.5-beta",
            "26.4.0.21-beta",
        ],
    });

    assert_eq!(
        manifest::neoforge_versions("1.21.1", &data).unwrap(),
        vec!["21.1.172", "21.1.1"]
    );
    assert_eq!(
        manifest::neoforge_versions("1.20.2", &data).unwrap(),
        vec!["20.2.87", "20.2.86"]
    );
    // 1.20.1 的 NeoForge 仍发布在 Forge 坐标下
    assert_eq!(
        manifest::neoforge_versions("1.20.1", &data).unwrap(),
        vec!["1.20.1-47.1.106"]
    );
    // 版本号跨过 26 后前缀不再对应 1.x，直接使用原版版本号
    assert_eq!(
        manifest::neoforge_versions("26.1", &data).unwrap(),
        vec!["26.1.0.5-beta"]
    );
    assert_eq!(
        manifest::neoforge_versions("26.4", &data).unwrap(),
        vec!["26.4.0.21-beta"]
    );
    // 没有 NeoForge 的版本、四位版本号、非数字开头都不是合法输入
    assert!(
        manifest::neoforge_versions("1.19.2", &data)
            .unwrap()
            .is_empty()
    );
    assert!(
        manifest::neoforge_versions("1.21.1.1", &data)
            .unwrap()
            .is_empty()
    );
    assert!(
        manifest::neoforge_versions("snapshot", &data)
            .unwrap()
            .is_empty()
    );
}

/// 安装器任务：版本 id、Maven 地址（走可配置镜像根）与文件路径
#[test]
fn neoforge_installer_builds_official_coordinates() {
    let (id, task) = manifest::neoforge_installer("1.21.1", "21.1.172").unwrap();
    assert_eq!(id, "neoforge-21.1.172");
    assert_eq!(
        task.url,
        "{neoforge_source}/net/neoforged/neoforge/21.1.172/neoforge-21.1.172-installer.jar"
    );
    assert!(task.save_path.ends_with("neoforge-21.1.172-installer.jar"));
    assert!(task.save_path.starts_with("temp-neoforge-21.1.172"));
    assert!(task.sha1.is_none());

    // 1.20.1 走 Forge 坐标，安装器写出的目录是 `1.20.1-forge-<build>`
    let (id, task) = manifest::neoforge_installer("1.20.1", "1.20.1-47.1.106").unwrap();
    assert_eq!(id, "1.20.1-forge-47.1.106");
    assert_eq!(
        task.url,
        "{neoforge_source}/net/neoforged/forge/1.20.1-47.1.106/forge-1.20.1-47.1.106-installer.jar"
    );

    // 版本不属于该原版、路径注入、不含 NeoForge 的版本都必须拒绝
    for (mc, version) in [
        ("1.20.2", "21.1.172"),
        ("1.19.2", "1.19.2-43.2.0"),
        ("1.21.1", "21.1.172/../../evil"),
        ("1.21.1", ""),
    ] {
        assert!(
            manifest::neoforge_installer(mc, version).is_err(),
            "{mc} / {version} should be rejected"
        );
    }
}

/// Quilt profile 必须确实继承所选原版并能启动，不能把错误页面写进版本目录
#[test]
fn quilt_profile_is_validated() {
    let id = "quilt-loader-0.27.1-1.21.1";
    let valid = serde_json::to_vec(&quilt_profile(id, "1.21.1")).unwrap();
    manifest::validate_profile(&valid, id, "1.21.1").unwrap();

    let wrong_id = serde_json::to_vec(&quilt_profile("other", "1.21.1")).unwrap();
    assert!(manifest::validate_profile(&wrong_id, id, "1.21.1").is_err());

    let wrong_parent = serde_json::to_vec(&quilt_profile(id, "1.20.1")).unwrap();
    assert!(manifest::validate_profile(&wrong_parent, id, "1.21.1").is_err());

    let mut no_main = quilt_profile(id, "1.21.1");
    no_main["mainClass"] = json!("");
    assert!(
        manifest::validate_profile(&serde_json::to_vec(&no_main).unwrap(), id, "1.21.1").is_err()
    );

    let mut no_libs = quilt_profile(id, "1.21.1");
    no_libs["libraries"] = json!({});
    assert!(
        manifest::validate_profile(&serde_json::to_vec(&no_libs).unwrap(), id, "1.21.1").is_err()
    );

    assert!(manifest::validate_profile(b"not json", id, "1.21.1").is_err());
}

/// 已存在的合法 Quilt profile 直接复用（不访问网络），损坏时拒绝
#[tokio::test]
async fn quilt_install_reuses_valid_profile_offline() {
    let dir = temp_dir("quilt-reuse");
    let id = "quilt-loader-0.27.1-1.21.1";
    let version_dir = dir.join("versions").join(id);
    std::fs::create_dir_all(&version_dir).unwrap();
    let path = version_dir.join(format!("{id}.json"));

    std::fs::write(
        &path,
        serde_json::to_vec(&quilt_profile(id, "1.21.1")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        manifest::download_quilt(&dir, "1.21.1", "0.27.1")
            .await
            .unwrap(),
        id
    );

    // 继承的原版不符：不能当作已安装复用
    std::fs::write(
        &path,
        serde_json::to_vec(&quilt_profile(id, "1.20.1")).unwrap(),
    )
    .unwrap();
    assert!(
        manifest::download_quilt(&dir, "1.21.1", "0.27.1")
            .await
            .is_err()
    );

    // 非法版本号在访问网络前就被拒绝
    assert!(
        manifest::download_quilt(&dir, "1.21.1", "../0.27.1")
            .await
            .is_err()
    );
}

/// 安装器结果校验：只接受继承所选原版且有主类的 profile，并支持旧版 Forge 目录名
#[test]
fn installed_profile_resolves_loader_output() {
    let dir = temp_dir("installed-profile");
    let versions = dir.join("versions");

    let write = |id: &str, parent: &str, main: &str| {
        let version_dir = versions.join(id);
        std::fs::create_dir_all(&version_dir).unwrap();
        std::fs::write(
            version_dir.join(format!("{id}.json")),
            json!({"id": id, "inheritsFrom": parent, "mainClass": main}).to_string(),
        )
        .unwrap();
    };

    // 现代 Forge
    write(
        "1.20.1-forge-47.1.106",
        "1.20.1",
        "cpw.mods.bootstraplauncher.BootstrapLauncher",
    );
    // 旧版 Forge 的目录名是 `<mc>-Forge<ver>-<mc>`
    write(
        "1.7.10-Forge10.13.4.1614-1.7.10",
        "1.7.10",
        "net.minecraft.launchwrapper.Launch",
    );
    // 继承关系不符的目录不能被当成安装结果
    write(
        "neoforge-21.1.172",
        "1.20.1",
        "net.neoforged.fml.startup.Client",
    );

    let forge = vec![
        "1.20.1-forge-47.1.106".to_owned(),
        "1.20.1-Forge47.1.106-1.20.1".to_owned(),
        "1.20.1-forge47.1.106-1.20.1".to_owned(),
    ];
    assert_eq!(
        manifest::installed_profile(&dir, &forge, "1.20.1").as_deref(),
        Some("1.20.1-forge-47.1.106")
    );

    let legacy = vec![
        "1.7.10-forge-10.13.4.1614".to_owned(),
        "1.7.10-Forge10.13.4.1614-1.7.10".to_owned(),
    ];
    assert_eq!(
        manifest::installed_profile(&dir, &legacy, "1.7.10").as_deref(),
        Some("1.7.10-Forge10.13.4.1614-1.7.10")
    );

    // 候选全不存在 / 主类为空 / 继承了别的原版都返回 None
    assert!(
        manifest::installed_profile(&dir, &["1.21.1-forge-52.0.1".to_owned()], "1.21.1").is_none()
    );
    assert!(
        manifest::installed_profile(&dir, &["neoforge-21.1.172".to_owned()], "1.21.1").is_none()
    );
}
