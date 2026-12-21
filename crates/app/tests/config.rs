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
