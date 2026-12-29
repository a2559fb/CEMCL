//! MirrorConfig URL 改写与版本 JSON 镜像回退官方源

use mc::MCType;
use mc::download::manifest::{MCDL, download_mc_with_mirrors};
use mc::download::{MirrorConfig, OFFICIAL_GAME_SOURCE};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cemcl-mc-mirrors-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn rewrites_mojang_fabric_and_quilt_urls() {
    let bmcl = MirrorConfig {
        game_source: "https://bmclapi2.bangbang93.com".into(),
        assets_source: "https://bmclapi2.bangbang93.com/assets".into(),
        libraries_source: "https://bmclapi2.bangbang93.com/maven".into(),
        fabric_source: "https://bmclapi2.bangbang93.com/maven".into(),
        forge_source: "https://bmclapi2.bangbang93.com".into(),
        neoforge_source: "https://bmclapi2.bangbang93.com/maven".into(),
    };

    assert_eq!(
        bmcl.rewrite_game_url("https://launchermeta.mojang.com/mc/game/version_manifest_v2.json")
            .as_deref(),
        Some("https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json")
    );
    assert_eq!(
        bmcl.rewrite_game_url("https://piston-meta.mojang.com/v1/packages/abc/17.json")
            .as_deref(),
        Some("https://bmclapi2.bangbang93.com/v1/packages/abc/17.json")
    );
    assert_eq!(
        bmcl.rewrite_game_url("https://piston-data.mojang.com/v1/objects/abc/client.jar")
            .as_deref(),
        Some("https://bmclapi2.bangbang93.com/v1/objects/abc/client.jar")
    );
    assert_eq!(
        bmcl.rewrite_game_url("https://launcher.mojang.com/v1/objects/def/client.jar")
            .as_deref(),
        Some("https://bmclapi2.bangbang93.com/v1/objects/def/client.jar")
    );
    assert_eq!(
        bmcl.rewrite_fabric_meta("https://meta.fabricmc.net/v2/versions/loader/1.21.1")
            .as_deref(),
        Some("https://bmclapi2.bangbang93.com/fabric-meta/v2/versions/loader/1.21.1")
    );
    assert_eq!(
        bmcl.rewrite_quilt_meta("https://meta.quiltmc.org/v3/versions/loader/1.21.1")
            .as_deref(),
        Some("https://bmclapi2.bangbang93.com/quilt-meta/v3/versions/loader/1.21.1")
    );
    assert!(bmcl.uses_bmclapi_neoforge());

    let official = MirrorConfig::default();
    assert_eq!(official.game_source, OFFICIAL_GAME_SOURCE);
    assert!(
        official
            .rewrite_game_url("https://piston-meta.mojang.com/v1/packages/abc/17.json")
            .is_none()
    );
    assert!(
        official
            .rewrite_fabric_meta("https://meta.fabricmc.net/v2/versions/loader/1.21.1")
            .is_none()
    );
    assert!(!official.uses_bmclapi_neoforge());
}

#[tokio::test]
async fn download_mc_falls_back_when_official_server_succeeds() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            hits_bg.fetch_add(1, Ordering::SeqCst);
            let body = r#"{"id":"1.21.1","type":"release"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let dir = temp_dir("mc-fallback");
    let mcdl = MCDL {
        game_type: MCType::Release,
        url: format!("http://{addr}/1.21.1.json"),
        version: "1.21.1".into(),
        sha1: None,
    };
    download_mc_with_mirrors(&dir, mcdl, &MirrorConfig::default())
        .await
        .unwrap();
    let saved = std::fs::read_to_string(dir.join("versions/1.21.1/1.21.1.json")).unwrap();
    assert!(saved.contains("1.21.1"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
