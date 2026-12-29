use app::{
    modpack::{
        CurseForgePackFile, ModpackFormat, ModpackLoader, build_modpack_tasks, extract_overrides,
        parse_modpack, resolve_curseforge_files, sanitize_instance_name, sanitize_relative_path,
    },
    version::{ConfigMC, VersionManager},
};
use serde_json::json;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use zip::{ZipWriter, write::SimpleFileOptions};

struct CwdGuard(PathBuf);

impl CwdGuard {
    fn enter(dir: &Path) -> Self {
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        Self(prev)
    }
}

impl Drop for CwdGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.0);
    }
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn sanitize_paths_and_instance_names() {
    assert_eq!(
        sanitize_relative_path("mods/sodium.jar").unwrap(),
        PathBuf::from("mods").join("sodium.jar")
    );
    assert_eq!(
        sanitize_relative_path("config\\sub\\a.toml").unwrap(),
        PathBuf::from("config").join("sub").join("a.toml")
    );
    for bad in [
        "",
        "/etc/passwd",
        "\\abs",
        "../evil",
        "mods/../../evil",
        "C:/evil",
        "a\0b",
    ] {
        assert!(
            sanitize_relative_path(bad).is_err(),
            "expected err for {bad:?}"
        );
    }

    assert_eq!(sanitize_instance_name("My/Pack:1*"), "My-Pack-1-");
    assert_eq!(sanitize_instance_name("   "), "Modpack");
    assert_eq!(sanitize_instance_name("Default"), "Modpack");
    assert_eq!(sanitize_instance_name("默认"), "Modpack");
    assert_eq!(sanitize_instance_name("..foo.."), "foo");
    assert_eq!(sanitize_instance_name(&"a".repeat(80)).len(), 64);
}

#[test]
fn parse_extract_and_build_tasks_for_mrpack() {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("pack.mrpack");
    let index = json!({
        "name": "Cool Pack",
        "versionId": "1.2.3",
        "summary": "A test pack",
        "dependencies": {
            "minecraft": "1.21.1",
            "fabric-loader": "0.16.0"
        },
        "files": [
            {
                "path": "mods/client-mod.jar",
                "hashes": { "sha1": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
                "env": { "client": "required", "server": "unsupported" },
                "downloads": [
                    "https://cdn.example/client-mod.jar",
                    "https://mirror.example/client-mod.jar"
                ],
                "fileSize": 1234
            },
            {
                "path": "mods/server-only.jar",
                "env": { "client": "unsupported", "server": "required" },
                "downloads": ["https://cdn.example/server-only.jar"],
                "fileSize": 99
            }
        ]
    })
    .to_string();

    write_zip(
        &archive,
        &[
            ("modrinth.index.json", index.as_bytes()),
            ("overrides/options.txt", b"lang:en_us"),
            ("overrides/config/a.toml", b"base=true"),
            ("client-overrides/config/a.toml", b"client=true"),
            ("client-overrides/config/only-client.toml", b"yes"),
        ],
    );

    let manifest = parse_modpack(&archive).unwrap();
    assert_eq!(manifest.format, ModpackFormat::Modrinth);
    assert_eq!(manifest.name, "Cool Pack");
    assert_eq!(manifest.version, "1.2.3");
    assert_eq!(manifest.summary, "A test pack");
    assert_eq!(manifest.mc_version, "1.21.1");
    assert_eq!(manifest.loader, ModpackLoader::Fabric("0.16.0".into()));
    assert_eq!(manifest.downloads.len(), 1);
    assert_eq!(
        manifest.downloads[0].rel_path,
        PathBuf::from("mods/client-mod.jar")
    );

    let dest = root.path().join("instance");
    let count = extract_overrides(&archive, &manifest.overrides_dir, &dest).unwrap();
    assert_eq!(count, 4);
    assert_eq!(fs::read(dest.join("options.txt")).unwrap(), b"lang:en_us");
    assert_eq!(
        fs::read(dest.join("config/a.toml")).unwrap(),
        b"client=true"
    );
    assert_eq!(
        fs::read(dest.join("config/only-client.toml")).unwrap(),
        b"yes"
    );

    let tasks = build_modpack_tasks(&dest, &manifest.downloads).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].url, "https://cdn.example/client-mod.jar");
    assert_eq!(
        tasks[0].fallback_url.as_deref(),
        Some("https://mirror.example/client-mod.jar")
    );
    assert_eq!(
        tasks[0].sha1.as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert_eq!(tasks[0].expected_size, Some(1234));
    assert_eq!(tasks[0].save_path, dest.join("mods/client-mod.jar"));

    // Verify all remaining loader keys parse properly
    for (dep_key, dep_val, expected) in [
        (
            "quilt-loader",
            "0.25.0",
            ModpackLoader::Quilt("0.25.0".into()),
        ),
        (
            "neoforge",
            "21.0.5",
            ModpackLoader::NeoForge("21.0.5".into()),
        ),
        ("forge", "47.2.0", ModpackLoader::Forge("47.2.0".into())),
    ] {
        let p = root.path().join(format!("{dep_key}.mrpack"));
        let idx = json!({
            "name": "L",
            "dependencies": { "minecraft": "1.21", dep_key: dep_val },
            "files": []
        })
        .to_string();
        write_zip(&p, &[("modrinth.index.json", idx.as_bytes())]);
        assert_eq!(parse_modpack(&p).unwrap().loader, expected);
    }
    let vanilla = root.path().join("vanilla.mrpack");
    write_zip(
        &vanilla,
        &[(
            "modrinth.index.json",
            br#"{"name":"V","dependencies":{"minecraft":"1.21"},"files":[]}"#,
        )],
    );
    assert_eq!(
        parse_modpack(&vanilla).unwrap().loader,
        ModpackLoader::Vanilla
    );

    // Zip-Slip inside overrides must fail closed
    let slip = root.path().join("slip.mrpack");
    write_zip(
        &slip,
        &[
            (
                "modrinth.index.json",
                br#"{"name":"Slip","dependencies":{"minecraft":"1.21"},"files":[]}"#,
            ),
            ("overrides/../../evil.txt", b"boom"),
        ],
    );
    assert!(extract_overrides(&slip, "overrides", &dest).is_err());
    assert!(!root.path().join("evil.txt").exists());
}

#[tokio::test]
async fn parse_curseforge_modpack_and_resolve_files_with_cdn_fallback() {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("cf-pack.zip");
    let manifest_json = json!({
        "name": "CF Pack",
        "version": "2.0",
        "overrides": "custom-overrides",
        "minecraft": {
            "version": "1.20.1",
            "modLoaders": [{"id": "forge-47.2.20", "primary": true}]
        },
        "files": [
            {"projectID": 11, "fileID": 123456, "required": true},
            {"projectID": 22, "fileID": 234567, "required": true},
            {"projectID": 33, "fileID": 345678, "required": false}
        ]
    })
    .to_string();
    write_zip(
        &archive,
        &[
            ("manifest.json", manifest_json.as_bytes()),
            ("custom-overrides/config/cf.cfg", b"ok"),
        ],
    );

    let manifest = parse_modpack(&archive).unwrap();
    assert_eq!(manifest.format, ModpackFormat::CurseForge);
    assert_eq!(manifest.loader, ModpackLoader::Forge("47.2.20".into()));
    assert_eq!(manifest.overrides_dir, "custom-overrides");
    assert_eq!(manifest.cf_files.len(), 2);

    let dest = root.path().join("cf-instance");
    assert_eq!(
        extract_overrides(&archive, &manifest.overrides_dir, &dest).unwrap(),
        1
    );
    assert_eq!(fs::read(dest.join("config/cf.cfg")).unwrap(), b"ok");

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("POST /curseforge/v1/mods/files "));
        let mut len = 0usize;
        loop {
            line.clear();
            if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = n.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; len];
        stream.read_exact(&mut body).await.unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["fileIds"], json!([123456, 234567]));
        let reply = json!({
            "data": [
                {
                    "id": 123456,
                    "fileName": "direct.jar",
                    "downloadUrl": "https://edge.forgecdn.net/files/direct.jar",
                    "fileLength": 100,
                    "hashes": [{"algo": 1, "value": "1111111111111111111111111111111111111111"}]
                },
                {
                    "id": 234567,
                    "fileName": "no url.jar",
                    "downloadUrl": null,
                    "fileLength": 200,
                    "hashes": []
                }
            ]
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
            reply.len()
        );
        stream.write_all(resp.as_bytes()).await.unwrap();
    });

    let api_base = format!("http://127.0.0.1:{port}");
    let resolved = resolve_curseforge_files(
        &api_base,
        &[
            CurseForgePackFile {
                project_id: 11,
                file_id: 123456,
                required: true,
            },
            CurseForgePackFile {
                project_id: 22,
                file_id: 234567,
                required: true,
            },
        ],
    )
    .await
    .unwrap();
    assert_eq!(resolved.len(), 2);
    assert_eq!(resolved[0].rel_path, PathBuf::from("mods/direct.jar"));
    assert_eq!(
        resolved[0].urls,
        vec![
            "https://edge.forgecdn.net/files/direct.jar".to_owned(),
            format!("{api_base}/files/123/456/direct.jar"),
        ]
    );
    assert_eq!(resolved[1].rel_path, PathBuf::from("mods/no url.jar"));
    assert_eq!(
        resolved[1].urls,
        vec![format!("{api_base}/files/234/567/no%20url.jar")]
    );
    server.await.unwrap();
}

#[test]
fn create_named_instance_handles_collisions_and_description() {
    let root = tempfile::tempdir().unwrap();
    let _cwd = CwdGuard::enter(root.path());
    let mc_root = PathBuf::from(".minecraft");
    fs::create_dir_all(mc_root.join("versions/1.21")).unwrap();
    fs::write(
        mc_root.join("versions/1.21/1.21.json"),
        r#"{"type":"release"}"#,
    )
    .unwrap();

    let mut manager = VersionManager::new(ConfigMC {
        path: mc_root,
        ..Default::default()
    })
    .unwrap();

    let k1 = manager
        .create_named_instance("1.21", "My Pack", "First install")
        .unwrap();
    let k2 = manager
        .create_named_instance("1.21", "My Pack", "Second install")
        .unwrap();
    assert_eq!(k1, "1.21/My Pack");
    assert_eq!(k2, "1.21/My Pack 2");
    assert_eq!(
        manager
            .get_version_list()
            .iter()
            .find(|v| v.key() == k1)
            .unwrap()
            .description,
        "First install"
    );
    assert_eq!(
        manager
            .get_version_list()
            .iter()
            .find(|v| v.key() == k2)
            .unwrap()
            .description,
        "Second install"
    );
}
