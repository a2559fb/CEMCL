//! Quilt/NeoForge（以及旧版 Forge）的库下载与启动参数组装（全部离线）

use mc::MCInstallation;
use mc::MCType;
use mc::account::{Account, AccountType};
use mc::download::download_libraries;
use mc::launch::get_launch_command;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cemcl-launch-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_json(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

/// 一份能离线组装的最小原版配置：客户端和资源索引都已存在
fn vanilla_fixture(root: &Path, mc: &str) {
    write_json(
        &root.join("assets/indexes/17.json"),
        &json!({"objects": {}}),
    );
    write_json(
        &root.join(format!("versions/{mc}/{mc}.json")),
        &json!({
            "id": mc,
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "assetIndex": {"id": "17", "url": "https://example.invalid/17.json"},
            "downloads": {"client": {"url": "https://example.invalid/client.jar", "size": 0}},
            "libraries": [],
            "arguments": {
                "game": ["--username", "${auth_player_name}", "--version", "${version_name}"],
                "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
            }
        }),
    );
}

/// 给 loader 版本放一个已存在的客户端 jar，避免组装参数时触发下载
fn client_jar(root: &Path, version: &str) -> PathBuf {
    let path = root.join(format!("versions/{version}/{version}.jar"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"jar").unwrap();
    path
}

fn installation(version: &str) -> MCInstallation {
    MCInstallation {
        instance_id: None,
        loader_profile: None,
        icon: None,
        description: String::new(),
        game_args: Vec::new(),
        game_type: MCType::Release,
        height: 480,
        java_index: None,
        jvm_args: Vec::new(),
        separated: false,
        version: version.to_owned(),
        width: 854,
        wrapper: String::new(),
        xms: "1G".to_owned(),
        xmx: "2G".to_owned(),
    }
}

#[tokio::test]
async fn instance_uses_private_game_dir_and_physical_client() {
    let root = temp_dir("custom-instance");
    vanilla_fixture(&root, "1.21.1");
    let jar = client_jar(&root, "1.21.1");
    let mut game = installation("1.21.1");
    assert_eq!(game.id(), "1.21.1");
    game.instance_id = Some("private".into());
    game.game_args = vec!["--gameDir".into(), "${game_directory}".into()];
    let (cmd, _) = get_launch_command(&account(), &game, &root).await.unwrap();
    let dir = root.join("instances/1.21.1/private");
    assert!(dir.is_dir());
    assert!(cmd.contains(&dir.to_string_lossy().into_owned()));
    assert!(cmd.contains(&game.version));
    assert!(cmd.iter().any(|arg| arg.contains(jar.to_str().unwrap())));
    std::fs::remove_dir_all(root).unwrap();
}

fn account() -> Account {
    Account {
        access_token: "token".to_owned(),
        account_type: AccountType::Legacy,
        auth_server: String::new(),
        client_token: String::new(),
        expires_at: 0,
        prefetched_metadata: String::new(),
        refresh_token: String::new(),
        uuid: "00000000-0000-0000-0000-000000000000".to_owned(),
        user_name: "Steve".to_owned(),
    }
}

/// 只有 maven 坐标的库按各自仓库下载；classifier 进文件名而不是目录
#[tokio::test]
async fn maven_only_libraries_use_their_own_repository() {
    let dir = temp_dir("maven-libs");
    let node = json!([
        {"name": "org.quiltmc:quilt-loader:0.27.1",
         "url": "https://maven.quiltmc.org/repository/release/"},
        {"name": "net.fabricmc:sponge-mixin:0.15.4+mixin.0.8.7",
         "url": "https://maven.fabricmc.net/"},
        {"name": "net.neoforged:mergetool:2.0.0:api@jar",
         "url": "https://maven.neoforged.net/releases"},
    ]);

    let tasks = download_libraries(&node, &dir, &dir, "{libraries_source}", "{fabric_source}")
        .await
        .unwrap();
    assert_eq!(tasks.len(), 3);

    let lib = dir.join("libraries");
    assert_eq!(
        tasks[0].save_path,
        lib.join("org/quiltmc/quilt-loader/0.27.1/quilt-loader-0.27.1.jar")
    );
    assert_eq!(
        tasks[0].url,
        "https://maven.quiltmc.org/repository/release/org/quiltmc/quilt-loader/0.27.1/quilt-loader-0.27.1.jar"
    );
    assert_eq!(
        tasks[0].sha1_url.as_deref(),
        Some(&format!("{}.sha1", tasks[0].url)[..])
    );

    // fabric 仓库仍走可配置镜像，版本号里的 `+` 原样保留
    assert!(tasks[1].url.starts_with("{fabric_source}/"));
    assert!(
        tasks[1]
            .url
            .ends_with("sponge-mixin-0.15.4+mixin.0.8.7.jar")
    );

    assert_eq!(
        tasks[2].save_path,
        lib.join("net/neoforged/mergetool/2.0.0/mergetool-2.0.0-api.jar")
    );
    assert_eq!(
        tasks[2].url,
        "https://maven.neoforged.net/releases/net/neoforged/mergetool/2.0.0/mergetool-2.0.0-api.jar"
    );

    // 坐标注入不能写到库目录之外
    let bad = json!([{"name": "org.evil:../../../x:1.0", "url": "https://example.invalid/"}]);
    let tasks = download_libraries(&bad, &dir, &dir, "{libraries_source}", "{fabric_source}")
        .await
        .unwrap();
    assert!(tasks.is_empty());
}

/// Quilt profile：继承原版、主类与参数来自 loader，classpath 同时含 loader 库和客户端 jar
#[tokio::test]
async fn quilt_launch_merges_parent_profile() {
    let root = temp_dir("quilt-launch");
    let mc = "1.21.1";
    let id = "quilt-loader-0.27.1-1.21.1";
    vanilla_fixture(&root, mc);
    let jar = client_jar(&root, id);

    write_json(
        &root.join(format!("versions/{id}/{id}.json")),
        &json!({
            "id": id,
            "inheritsFrom": mc,
            "type": "release",
            "mainClass": "org.quiltmc.loader.impl.launch.knot.KnotClient",
            "arguments": {"game": [], "jvm": ["-XX:+UnlockDiagnosticVMOptions"]},
            "libraries": [
                {"name": "org.quiltmc:quilt-loader:0.27.1",
                 "url": "https://maven.quiltmc.org/repository/release/"},
                {"name": "net.fabricmc:intermediary:1.21.1",
                 "url": "https://maven.fabricmc.net/"},
            ],
        }),
    );

    let (cmd, tasks) = get_launch_command(&account(), &installation(id), &root)
        .await
        .unwrap();

    assert!(cmd.contains(&"org.quiltmc.loader.impl.launch.knot.KnotClient".to_owned()));
    assert!(cmd.contains(&"-Xmx2G".to_owned()));
    assert!(cmd.contains(&"Steve".to_owned()));
    assert!(cmd.contains(&id.to_owned()));
    assert!(cmd.contains(&"-XX:+UnlockDiagnosticVMOptions".to_owned()));

    let cp = cmd
        .iter()
        .find(|arg| arg.contains("quilt-loader-0.27.1.jar"))
        .expect("loader library must be on the classpath");
    assert!(cp.contains(&root.join("libraries").to_string_lossy().to_string()[..]));
    assert!(cp.contains(&jar.to_string_lossy().to_string()[..]));

    // 不允许把未替换的占位符交给游戏
    assert!(!cmd.iter().any(|arg| arg.contains("${")));

    // A switched group must resolve the new profile and client without moving instance data.
    let mut switched = installation("quilt-old");
    switched.loader_profile = Some(id.into());
    switched.instance_id = Some("my-world".into());
    switched.game_args = vec!["--gameDir".into(), "${game_directory}".into()];
    let (new_cmd, _) = get_launch_command(&account(), &switched, &root)
        .await
        .unwrap();
    assert!(new_cmd.contains(&id.to_owned()));
    assert!(
        new_cmd.contains(
            &root
                .join("instances/quilt-old/my-world")
                .to_string_lossy()
                .into_owned()
        )
    );
    assert!(new_cmd.contains(cp));

    // 缺失的 loader 库被安排下载，客户端 jar 已存在则跳过
    assert_eq!(tasks.len(), 2);
    assert!(tasks.iter().all(|task| !task.url.contains("client.jar")));
}

/// NeoForge profile：`${library_directory}`/`${version_name}`/`${classpath_separator}` 必须替换
#[tokio::test]
async fn neoforge_launch_substitutes_module_path_variables() {
    let root = temp_dir("neoforge-launch");
    let mc = "1.21.1";
    let id = "neoforge-21.1.172";
    vanilla_fixture(&root, mc);
    client_jar(&root, id);

    write_json(
        &root.join(format!("versions/{id}/{id}.json")),
        &json!({
            "id": id,
            "inheritsFrom": mc,
            "type": "release",
            "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
            "arguments": {
                "game": ["--launchTarget", "forgeclient", "--fml.mcVersion", "${version_name}"],
                "jvm": [
                    "-Djava.net.preferIPv6Addresses=system",
                    "-DignoreList=client-extra,${version_name}.jar",
                    "-DlibraryDirectory=${library_directory}",
                    "-p",
                    "${library_directory}/cpw/mods/bootstraplauncher/2.0.2/bootstraplauncher-2.0.2.jar${classpath_separator}${library_directory}/cpw/mods/securejarhandler/3.0.8/securejarhandler-3.0.8.jar",
                ],
            },
            "libraries": [{
                "name": "cpw.mods:bootstraplauncher:2.0.2@jar",
                "downloads": {"artifact": {
                    "path": "cpw/mods/bootstraplauncher/2.0.2/bootstraplauncher-2.0.2.jar",
                    "url": "https://maven.neoforged.net/releases/cpw/mods/bootstraplauncher/2.0.2/bootstraplauncher-2.0.2.jar",
                    "size": 10
                }},
            }],
        }),
    );

    let (cmd, _) = get_launch_command(&account(), &installation(id), &root)
        .await
        .unwrap();

    let library_dir = root.join("libraries").to_string_lossy().into_owned();
    assert!(cmd.contains(&"cpw.mods.bootstraplauncher.BootstrapLauncher".to_owned()));
    assert!(cmd.contains(&format!("-DignoreList=client-extra,{id}.jar")));
    assert!(cmd.contains(&format!("-DlibraryDirectory={library_dir}")));
    assert!(cmd.contains(&format!(
        "{library_dir}/cpw/mods/bootstraplauncher/2.0.2/bootstraplauncher-2.0.2.jar:{library_dir}/cpw/mods/securejarhandler/3.0.8/securejarhandler-3.0.8.jar"
    )));
    // 参数里的 version_name 也应该是 loader 版本
    let fml = cmd
        .iter()
        .position(|arg| arg == "--fml.mcVersion")
        .expect("game args must be present");
    assert_eq!(cmd[fml + 1], id);
    assert!(!cmd.iter().any(|arg| arg.contains("${")));
}
