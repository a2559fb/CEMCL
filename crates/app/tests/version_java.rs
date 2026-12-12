//! mod loader 版本的 Java 要求：profile 没有 javaVersion 时沿 inheritsFrom 读取原版要求
//!
//! 只使用临时目录中的假 JDK（release 文件），不读取本机 Java，也不执行任何进程。

use app::java::JavaManager;
use app::version::{ConfigMC, VersionManager};
use java::java::JavaInstallation;
use std::{
    fs::{create_dir_all, remove_dir_all, write},
    path::{Path, PathBuf},
};

/// 切换进程工作目录的测试串行执行
static CWD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_jdk(root: &Path, name: &str, version: &str) -> PathBuf {
    let dir = root.join(name);
    create_dir_all(&dir).unwrap();
    write(dir.join("release"), format!("JAVA_VERSION=\"{version}\"\n")).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

fn write_json(root: &Path, relative: &str, value: serde_json::Value) {
    let path = root.join(relative);
    create_dir_all(path.parent().unwrap()).unwrap();
    write(path, value.to_string()).unwrap();
}

fn config() -> ConfigMC {
    ConfigMC {
        height: 600,
        path: PathBuf::from(".minecraft"),
        width: 800,
        wrapper: String::new(),
        xms: "1G".to_string(),
        xmx: "2G".to_string(),
    }
}

#[test]
fn loader_version_uses_parent_java_requirement() {
    let _cwd = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("cemcl-version-java-{}", std::process::id()));
    let _ = remove_dir_all(&root);
    create_dir_all(&root).unwrap();
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(&root).unwrap();

    let jdk17 = write_jdk(&root, "jdk17", "17.0.11");

    // 1.21.1 需要 Java 21；loader profile 不写 javaVersion，只能从父版本得知
    write_json(
        &root,
        ".minecraft/versions/1.21.1/1.21.1.json",
        serde_json::json!({"id": "1.21.1", "type": "release", "javaVersion": {"majorVersion": 21}}),
    );
    write_json(
        &root,
        ".minecraft/versions/quilt-loader-0.27.1-1.21.1/quilt-loader-0.27.1-1.21.1.json",
        serde_json::json!({
            "id": "quilt-loader-0.27.1-1.21.1",
            "inheritsFrom": "1.21.1",
            "mainClass": "org.quiltmc.loader.impl.launch.knot.KnotClient",
            "type": "release",
        }),
    );
    // loader profile 自己写的 javaVersion 优先于父版本
    write_json(
        &root,
        ".minecraft/versions/1.19.2/1.19.2.json",
        serde_json::json!({"id": "1.19.2", "type": "release", "javaVersion": {"majorVersion": 21}}),
    );
    write_json(
        &root,
        ".minecraft/versions/legacy-loader-1.0/legacy-loader-1.0.json",
        serde_json::json!({
            "id": "legacy-loader-1.0",
            "inheritsFrom": "1.19.2",
            "type": "release",
            "javaVersion": {"majorVersion": 17},
        }),
    );
    write_json(
        &root,
        "versions.json",
        serde_json::json!({"current": 0, "versions": {
            "quilt-loader-0.27.1-1.21.1": {},
            "legacy-loader-1.0": {},
        }}),
    );

    // 只装 Java 17：需要 21 的版本必须留空，而自己声明 17 的 loader 版本要能选中
    let detected = vec![JavaInstallation::new(jdk17.clone()).unwrap()];
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let java = JavaManager::new_with_detected(tx, detected).unwrap();

    let mut versions = VersionManager::new(config()).unwrap();
    versions.resolve_java_indices(&java);

    let installation = |version: &str| {
        versions
            .get_version_list()
            .iter()
            .find(|v| v.version == version)
            .unwrap()
    };

    // 父版本要求 Java 21，loader profile 没写要求 → 继承父版本，找不到兼容 Java
    assert_eq!(installation("quilt-loader-0.27.1-1.21.1").java_index, None);

    let legacy = installation("legacy-loader-1.0");
    let index = legacy
        .java_index
        .expect("loader's own javaVersion must win over the parent's");
    assert_eq!(
        java.get_java_list()[index as usize].get_path(),
        jdk17.as_path()
    );

    std::env::set_current_dir(old_cwd).unwrap();
    let _ = remove_dir_all(&root);
}
