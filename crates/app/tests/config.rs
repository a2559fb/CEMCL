//! ConfigManager：缺失或非法配置字段回退默认值

use app::config::ConfigManager;
use std::{
    fs::{create_dir_all, remove_dir_all, write},
    path::PathBuf,
    sync::Mutex,
};

static CWD_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn load_falls_back_to_defaults_for_missing_fields() {
    let _cwd = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("cemcl-config-fallback-{}", std::process::id()));
    let _ = remove_dir_all(&root);
    create_dir_all(&root).unwrap();
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(&root).unwrap();

    // 仅提供极少字段的旧/残缺配置文件，不应导致初始化失败
    write(
        "config.json",
        r#"{"game_path": "custom_mc", "concurrency": 0}"#,
    )
    .unwrap();

    let (cfg, dl, mc) = ConfigManager::load().unwrap();
    assert_eq!(cfg.general().game_path, PathBuf::from("custom_mc"));
    assert_eq!(mc.path, PathBuf::from("custom_mc"));
    assert_eq!(dl.concurrency, 1);
    assert!(!dl.assets_source.is_empty());
    assert!(!mc.xmx.is_empty());

    std::env::set_current_dir(old_cwd).unwrap();
    let _ = remove_dir_all(&root);
}

#[tokio::test]
async fn proxy_round_trips_and_invalid_proxy_is_rejected() {
    let _cwd = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(temp.path()).unwrap();

    let (mut cfg, dl, mc) = ConfigManager::load().unwrap();
    assert!(dl.proxy.is_empty());
    let mut downloader = downloader::DownloadManager::new(dl.clone().into());
    let mut versions = app::version::VersionManager::new(mc.clone()).unwrap();

    // Presets produce distinct BMCLAPI / official mirror configs and populate fallback mirrors
    let bmcl = app::config::ConfigDL::bmclapi();
    assert!(bmcl.game_source.contains("bmclapi2.bangbang93.com"));
    let dl_cfg: downloader::Config = bmcl.clone().into();
    assert_eq!(
        dl_cfg
            .fallback_mirrors
            .get("game_source")
            .map(String::as_str),
        Some(mc::download::OFFICIAL_GAME_SOURCE)
    );

    // Invalid proxy is rejected without leaking credentials
    let mut bad_dl = bmcl.clone();
    bad_dl.proxy = "ftp://user:topsecret@127.0.0.1:21".into();
    let err = cfg
        .apply(
            frontend::Config {
                general: cfg.general().clone().into(),
                dl: bad_dl.into(),
                mc: mc.clone().into(),
            },
            &mut downloader,
            &mut versions,
        )
        .unwrap_err();
    assert!(matches!(err, app::LauncherError::InvalidProxy));
    assert!(!err.to_string().contains("topsecret"));

    // Valid SOCKS5 proxy persists across reload
    let mut ok_dl = bmcl;
    ok_dl.proxy = "socks5://127.0.0.1:1080".into();
    cfg.apply(
        frontend::Config {
            general: cfg.general().clone().into(),
            dl: ok_dl.into(),
            mc: mc.into(),
        },
        &mut downloader,
        &mut versions,
    )
    .unwrap();
    let (reloaded, reloaded_dl, _) = ConfigManager::load().unwrap();
    assert_eq!(reloaded.proxy(), "socks5://127.0.0.1:1080");
    assert_eq!(reloaded_dl.proxy, "socks5://127.0.0.1:1080");
    assert!(
        reloaded_dl
            .assets_source
            .contains("bmclapi2.bangbang93.com")
    );

    std::env::set_current_dir(old_cwd).unwrap();
}

#[tokio::test]
async fn reload_path_preserves_versions_json_and_apply_preserves_valid_memory() {
    let _cwd = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(temp.path()).unwrap();

    let dir_a = temp.path().join("mc_a");
    let dir_b = temp.path().join("mc_b");
    let empty_dir = temp.path().join("mc_empty");
    create_dir_all(dir_a.join("versions/1.21.1")).unwrap();
    write(
        dir_a.join("versions/1.21.1/1.21.1.json"),
        r#"{"id":"1.21.1","type":"release"}"#,
    )
    .unwrap();
    create_dir_all(dir_b.join("versions/1.20.4")).unwrap();
    write(
        dir_b.join("versions/1.20.4/1.20.4.json"),
        r#"{"id":"1.20.4","type":"release"}"#,
    )
    .unwrap();

    let original_versions = r#"{"current":0,"versions":{"1.21.1":{"version":"1.21.1","game_type":"release","description":"keep"}}}"#;
    write("versions.json", original_versions).unwrap();

    let (mut cfg, dl, mut mc) = ConfigManager::load().unwrap();
    mc.path = dir_a.clone();
    mc.xms = "1G".into();
    mc.xmx = "2G".into();
    let mut downloader = downloader::DownloadManager::new(dl.into());
    let mut versions = app::version::VersionManager::new(mc.clone()).unwrap();
    assert_eq!(versions.get_version_list().len(), 1);
    assert_eq!(versions.get_version_list()[0].version, "1.21.1");

    // Reloading through an empty path must not wipe versions.json.
    let mut empty_mc = mc.clone();
    empty_mc.path = empty_dir;
    versions.reload_path(empty_mc).unwrap();
    assert!(versions.get_version_list().is_empty());
    assert_eq!(
        std::fs::read_to_string("versions.json").unwrap(),
        original_versions
    );

    // Reloading to dir_b picks up 1.20.4 immediately.
    let mut b_mc = mc.clone();
    b_mc.path = dir_b;
    versions.reload_path(b_mc).unwrap();
    assert_eq!(versions.get_version_list().len(), 1);
    assert_eq!(versions.get_version_list()[0].version, "1.20.4");

    // Invalid mid-edit memory keeps the previous valid xms/xmx in versions and config.json.
    let mut bad_mc = versions.get_config().clone();
    bad_mc.xms = "8G".into();
    bad_mc.xmx = "2G".into();
    let mut general = cfg.general().clone();
    general.game_path = versions.get_config().path.clone();
    cfg.apply(
        frontend::Config {
            general: general.into(),
            dl: app::config::ConfigDL::official().into(),
            mc: bad_mc.into(),
        },
        &mut downloader,
        &mut versions,
    )
    .unwrap();
    assert_eq!(versions.get_config().xms, "1G");
    assert_eq!(versions.get_config().xmx, "2G");
    let (_, _, reloaded_mc) = ConfigManager::load().unwrap();
    assert_eq!(reloaded_mc.xms, "1G");
    assert_eq!(reloaded_mc.xmx, "2G");

    std::env::set_current_dir(old_cwd).unwrap();
}
