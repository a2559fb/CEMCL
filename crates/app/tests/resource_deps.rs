use app::resources::{InstanceInfo, ResourceManager};
use downloader::DownloadManager;
use frontend::resources::{ResourceKind, ResourceSource};
use mc::{MCInstallation, MCType};
use serde_json::json;
use std::{collections::BTreeMap, fs, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::mpsc,
};

async fn spawn_mock_server(routes: BTreeMap<String, String>) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let routes = Arc::new(routes);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let key = line.split(['?', ' ']).take(2).collect::<Vec<_>>().join(" ");
                loop {
                    line.clear();
                    if stream.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let (status, body) = match routes.get(&key) {
                    Some(body) => ("200 OK", body.as_str()),
                    None => ("404 Not Found", "{}"),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (port, handle)
}

fn fabric_installation(game_path: &std::path::Path) -> MCInstallation {
    let profile_dir = game_path.join("versions/1.21-fabric");
    fs::create_dir_all(&profile_dir).unwrap();
    fs::write(
        profile_dir.join("1.21-fabric.json"),
        json!({"id": "1.21-fabric", "inheritsFrom": "1.21"}).to_string(),
    )
    .unwrap();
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
        separated: true,
        version: "1.21-fabric".into(),
        width: 800,
        wrapper: String::new(),
        xms: String::new(),
        xmx: String::new(),
    }
}

#[tokio::test]
async fn modrinth_resolves_transitive_required_deps_and_avoids_cycles_and_existing() {
    let root = tempfile::tempdir().unwrap();
    let inst = fabric_installation(root.path());
    let mods_dir = inst.game_dir(root.path()).join("mods");
    fs::create_dir_all(&mods_dir).unwrap();
    // Already installed (disabled) mod B should NOT be redownloaded, yet its dep C MUST still be resolved
    fs::write(mods_dir.join("mod-b.jar.disabled"), b"b").unwrap();

    let routes = BTreeMap::from([
        (
            "GET /v2/project/projA".into(),
            json!({"title": "Mod A", "slug": "mod-a", "project_type": "mod"}).to_string(),
        ),
        (
            "GET /v2/project/projA/version".into(),
            json!([{
                "id": "verA",
                "project_id": "projA",
                "version_number": "1.0.0",
                "game_versions": ["1.21"],
                "loaders": ["fabric"],
                "files": [{"filename": "mod-a.jar", "url": "https://cdn.example/mod-a.jar", "primary": true, "size": 10}],
                "dependencies": [
                    {"dependency_type": "required", "project_id": "projB"},
                    {"dependency_type": "optional", "project_id": "projOpt"}
                ]
            }])
            .to_string(),
        ),
        (
            "GET /v2/project/projB/version".into(),
            json!([{
                "id": "verB",
                "project_id": "projB",
                "version_number": "2.0.0",
                "game_versions": ["1.21"],
                "loaders": ["fabric"],
                "files": [{"filename": "mod-b.jar", "url": "https://cdn.example/mod-b.jar", "primary": true, "size": 20}],
                "dependencies": [
                    {"dependency_type": "required", "project_id": "projA"},
                    {"dependency_type": "required", "project_id": "projC"}
                ]
            }])
            .to_string(),
        ),
        (
            "GET /v2/project/projC/version".into(),
            json!([{
                "id": "verC",
                "project_id": "projC",
                "version_number": "3.0.0",
                "game_versions": ["1.21"],
                "loaders": ["fabric"],
                "files": [{"filename": "mod-c.jar", "url": "https://cdn.example/mod-c.jar", "primary": true, "size": 30}],
                "dependencies": [
                    {"dependency_type": "required", "project_id": "projB"}
                ]
            }])
            .to_string(),
        ),
    ]);
    let (port, server) = spawn_mock_server(routes).await;
    let base = format!("http://127.0.0.1:{port}/v2");
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut manager = ResourceManager::new_with_endpoints(tx, base.clone(), base);
    let info = InstanceInfo {
        mc_version: Some("1.21".into()),
        loader: Some("fabric".into()),
        game_dir: inst.game_dir(root.path()),
    };

    manager
        .select(
            ResourceSource::Modrinth,
            ResourceKind::Mod,
            "projA",
            &[(0, info)],
        )
        .await
        .unwrap();

    let downloader = DownloadManager::new(Default::default());
    let (_id, save_path, tasks) = manager
        .prepare_download_tasks(
            ResourceSource::Modrinth,
            ResourceKind::Mod,
            "projA",
            "verA",
            Some(&inst),
            root.path(),
            &downloader,
        )
        .await
        .unwrap();

    assert_eq!(save_path, mods_dir.join("mod-a.jar"));
    let names: Vec<String> = tasks
        .iter()
        .map(|t| {
            t.save_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, vec!["mod-a.jar", "mod-c.jar"]);
    server.abort();
}

#[tokio::test]
async fn curseforge_resolves_required_deps_with_mcim_cdn_fallback() {
    let root = tempfile::tempdir().unwrap();
    let inst = fabric_installation(root.path());
    let mods_dir = inst.game_dir(root.path()).join("mods");

    let routes = BTreeMap::from([
        (
            "GET /curseforge/v1/mods/100".into(),
            json!({"data": {"name": "Main CF"}}).to_string(),
        ),
        (
            "GET /curseforge/v1/mods/100/files".into(),
            json!({"data": [{
                "id": 123456,
                "modId": 100,
                "fileName": "main.jar",
                "displayName": "main 1.0",
                "downloadUrl": "https://cdn.example/main.jar",
                "gameVersions": ["1.21", "Fabric"],
                "fileLength": 11,
                "dependencies": [
                    {"modId": 200, "relationType": 3},
                    {"modId": 300, "relationType": 2}
                ]
            }]})
            .to_string(),
        ),
        (
            "GET /curseforge/v1/mods/200/files".into(),
            json!({"data": [{
                "id": 234567,
                "modId": 200,
                "fileName": "dep lib.jar",
                "displayName": "dep 2.0",
                "downloadUrl": null,
                "gameVersions": ["1.21", "Fabric"],
                "fileLength": 22,
                "dependencies": []
            }]})
            .to_string(),
        ),
    ]);
    let (port, server) = spawn_mock_server(routes).await;
    let base = format!("http://127.0.0.1:{port}");
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut manager = ResourceManager::new_with_endpoints(tx, format!("{base}/v2"), base.clone());
    let info = InstanceInfo {
        mc_version: Some("1.21".into()),
        loader: Some("fabric".into()),
        game_dir: inst.game_dir(root.path()),
    };

    manager
        .select(
            ResourceSource::CurseForge,
            ResourceKind::Mod,
            "100",
            &[(0, info)],
        )
        .await
        .unwrap();

    let downloader = DownloadManager::new(Default::default());
    let (_id, save_path, tasks) = manager
        .prepare_download_tasks(
            ResourceSource::CurseForge,
            ResourceKind::Mod,
            "100",
            "123456",
            Some(&inst),
            root.path(),
            &downloader,
        )
        .await
        .unwrap();

    assert_eq!(save_path, mods_dir.join("main.jar"));
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[1].save_path, mods_dir.join("dep lib.jar"));
    assert_eq!(tasks[1].url, format!("{base}/files/234/567/dep%20lib.jar"));
    server.abort();
}
