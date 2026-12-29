use app::{LauncherError, mod_updates::resolve_loopback, resources::InstanceInfo};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{collections::BTreeMap, fs};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

fn hash(data: &str) -> String {
    utils::to_hex(&Sha512::digest(data.as_bytes()))
}

fn required(project: Option<&str>, version: Option<&str>) -> Value {
    json!({"dependency_type":"required", "project_id":project, "version_id":version})
}

// The version ID doubles as the jar contents, making each expected digest distinct.
fn version(project: &str, id: &str, deps: Vec<Value>) -> Value {
    json!({
        "project_id":project, "id":id, "dependencies":deps,
        "loaders":["fabric"], "game_versions":["1.21"],
        "date_published":"2025-01-01T00:00:00Z",
        "files":[{"filename":format!("{id}.jar"), "url":format!("/files/{id}"),
            "primary":true, "size":id.len(), "hashes":{"sha512":hash(id)}}]
    })
}

struct Fixture {
    _temp: tempfile::TempDir,
    instance: InstanceInfo,
    installed: Value,
    routes: BTreeMap<String, String>,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().to_owned();
        fs::create_dir(game_dir.join("mods")).unwrap();
        Self {
            _temp: temp,
            instance: InstanceInfo {
                game_dir,
                mc_version: Some("1.21".into()),
                loader: Some("fabric".into()),
            },
            installed: json!({}),
            routes: BTreeMap::new(),
        }
    }

    fn install(&mut self, name: &str, v: Value) {
        let id = v["id"].as_str().unwrap();
        fs::write(self.instance.game_dir.join("mods").join(name), id).unwrap();
        let digest = hash(id);
        self.installed[digest] = v;
    }

    fn latest(&mut self, v: Value) {
        let project = v["project_id"].as_str().unwrap();
        self.routes.insert(
            format!("GET /v2/project/{project}/version"),
            json!([v]).to_string(),
        );
    }

    fn files(&self) -> BTreeMap<String, String> {
        fs::read_dir(self.instance.game_dir.join("mods"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name().into_string().unwrap(),
                    fs::read_to_string(entry.path()).unwrap(),
                )
            })
            .collect()
    }

    async fn run(&self, file: &str, update: bool) -> Result<(), LauncherError> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut routes = self.routes.clone();
        routes.insert("POST /v2/version_files".into(), self.installed.to_string());
        let serve = async {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let request = line.split(['?', ' ']).take(2).collect::<Vec<_>>().join(" ");
                let mut len = 0;
                loop {
                    line.clear();
                    assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                stream.read_exact(&mut body).await.unwrap();
                if request == "POST /v2/version_files" {
                    let query: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(query["algorithm"], "sha512");
                    for digest in self.installed.as_object().unwrap().keys() {
                        assert!(query["hashes"].as_array().unwrap().contains(&json!(digest)));
                    }
                }
                let reply = routes
                    .get(&request)
                    .unwrap_or_else(|| panic!("unexpected request: {request}"))
                    .replace("\"/files/", &format!("\"http://127.0.0.1:{port}/files/"));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        };
        tokio::select! {
            result = resolve_loopback(&self.instance, file, update, port) => result,
            _ = serve => unreachable!(),
        }
    }

    async fn rejected(&self, reason: &str) {
        let before = self.files();
        let err = self.run("old.jar", true).await.unwrap_err();
        assert!(
            matches!(&err, LauncherError::Mod(msg) if msg.contains(reason)),
            "{err:?}"
        );
        assert_eq!(self.files(), before);
    }
}

#[tokio::test]
async fn update_preserves_disabled_suffix_and_checks_cycle_pins() {
    let mut f = Fixture::new();
    f.install("old.jar.disabled", version("A", "old", vec![]));
    f.latest(version("A", "new", vec![required(Some("B"), Some("dep"))]));
    f.routes.insert(
        "GET /v2/version/dep".into(),
        version("B", "dep", vec![required(Some("A"), Some("new"))]).to_string(),
    );
    f.routes.insert("GET /files/new".into(), "new".into());
    f.routes.insert("GET /files/dep".into(), "dep".into());
    f.run("old.jar.disabled", true).await.unwrap();
    assert_eq!(
        f.files(),
        BTreeMap::from([
            ("new.jar.disabled".into(), "new".into()),
            ("dep.jar".into(), "dep".into()),
        ])
    );
}

#[tokio::test]
async fn repair_keeps_installed_versions_and_follows_transitive_requirements() {
    let mut f = Fixture::new();
    f.install(
        "old.jar",
        version("A", "old", vec![required(Some("B"), None)]),
    );
    f.install(
        "b.jar",
        version(
            "B",
            "b",
            vec![
                required(None, Some("dep")),
                json!({"dependency_type":"optional", "project_id":"D"}),
            ],
        ),
    );
    f.routes.insert(
        "GET /v2/version/dep".into(),
        version("C", "dep", vec![]).to_string(),
    );
    f.routes.insert("GET /files/dep".into(), "dep".into());
    let mut expected = f.files();
    expected.insert("dep.jar".into(), "dep".into());
    f.run("old.jar", false).await.unwrap();
    assert_eq!(f.files(), expected);
}

#[tokio::test]
async fn duplicate_local_hash_is_not_silently_skipped() {
    let mut f = Fixture::new();
    f.install("old.jar", version("A", "old", vec![]));
    f.install("copy.jar.disabled", version("A", "old", vec![]));
    f.rejected("Duplicate installed mod hashes").await;
}

#[tokio::test]
async fn active_reverse_pins_and_incompatibilities_block_replacement() {
    let mut f = Fixture::new();
    f.install("old.jar", version("A", "old", vec![]));
    f.latest(version("A", "new", vec![]));
    for project in [Some("A"), None] {
        f.install(
            "b.jar",
            version("B", "b", vec![required(project, Some("old"))]),
        );
        f.rejected("requires A version old").await;
    }
    f.install(
        "b.jar",
        version(
            "B",
            "b",
            vec![json!({"dependency_type":"incompatible", "version_id":"new"})],
        ),
    );
    f.rejected("Incompatible mods").await;
}

#[tokio::test]
async fn conflicting_back_edge_is_not_ignored() {
    let mut f = Fixture::new();
    f.install("old.jar", version("A", "old", vec![]));
    f.latest(version("A", "new", vec![required(Some("B"), None)]));
    f.latest(version("B", "dep", vec![required(Some("A"), Some("old"))]));
    f.rejected("Conflicting versions").await;
}

#[tokio::test]
async fn bad_second_digest_discards_the_whole_stage() {
    let mut f = Fixture::new();
    f.install("old.jar", version("A", "old", vec![]));
    f.latest(version("A", "new", vec![required(Some("B"), None)]));
    f.latest(version("B", "dep", vec![]));
    f.routes.insert("GET /files/new".into(), "new".into());
    f.routes.insert("GET /files/dep".into(), "bad".into());
    f.rejected("verification failed: dep.jar").await;
}

#[tokio::test]
async fn rejects_unsafe_destinations_and_cross_origin_downloads() {
    let mut f = Fixture::new();
    f.install("old.jar", version("A", "old", vec![]));
    f.install("other.jar.disabled", version("B", "other", vec![]));
    for name in ["../escape.jar", "CON.jar", "dir\\file.jar"] {
        let mut v = version("A", "new", vec![]);
        v["files"][0]["filename"] = json!(name);
        f.latest(v);
        f.rejected("Unsafe mod filename").await;
    }
    let mut v = version("A", "new", vec![]);
    v["files"][0]["filename"] = json!("OTHER.jar");
    f.latest(v);
    f.rejected("filename conflict").await;
    let mut v = version("A", "new", vec![]);
    v["files"][0]["url"] = json!("http://127.0.0.1:1/file");
    f.latest(v);
    f.rejected("Invalid download metadata").await;
}

#[test]
fn curseforge_fingerprint_strips_whitespace_and_matches_known_values() {
    use app::mod_updates::curseforge_fingerprint;

    assert_eq!(curseforge_fingerprint(b""), 1540447798);
    assert_eq!(curseforge_fingerprint(b" \t\r\n "), 1540447798);
    assert_eq!(
        curseforge_fingerprint(b"ab cd\r\n\t"),
        curseforge_fingerprint(b"abcd")
    );
    assert_ne!(
        curseforge_fingerprint(b"mod-alpha"),
        curseforge_fingerprint(b"mod-beta")
    );
}

#[tokio::test]
async fn unknown_modrinth_file_falls_back_to_curseforge_dependencies() {
    use app::mod_updates::{curseforge_fingerprint, resolve_loopback_with_cf};
    use sha1::Sha1;

    let f = Fixture::new();
    let root_bytes = b"cf-root-jar";
    let dep_bytes = b"cf-dep-jar";
    let root_fp = curseforge_fingerprint(root_bytes);
    let dep_sha1 = utils::to_hex(&Sha1::digest(dep_bytes));
    fs::write(f.instance.game_dir.join("mods/cf-root.jar"), root_bytes).unwrap();

    // Modrinth server returns empty map (unknown file)
    let mr_listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let mr_port = mr_listener.local_addr().unwrap().port();
    let mr_server = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = mr_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut len = 0;
                loop {
                    line.clear();
                    if stream.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                let _ = stream.read_exact(&mut body).await;
                let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}";
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let cf_listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let cf_port = cf_listener.local_addr().unwrap().port();
    let fp_resp = json!({
        "data": {
            "exactMatches": [{
                "id": 1001,
                "file": {
                    "id": 5001,
                    "modId": 1001,
                    "fileName": "cf-root.jar",
                    "fileFingerprint": root_fp,
                    "gameVersions": ["1.21", "Fabric"],
                    "dependencies": [
                        {"modId": 2002, "relationType": 3},
                        {"modId": 3003, "relationType": 2}
                    ]
                }
            }]
        }
    })
    .to_string();
    let dep_files_resp = json!({
        "data": [{
            "id": 6002,
            "modId": 2002,
            "fileName": "cf-dep.jar",
            "downloadUrl": null,
            "gameVersions": ["1.21", "Fabric"],
            "fileDate": "2025-02-01T00:00:00Z",
            "fileLength": dep_bytes.len(),
            "hashes": [{"algo": 1, "value": dep_sha1}],
            "dependencies": []
        }]
    })
    .to_string();
    let dep_payload = dep_bytes.to_vec();
    let cf_server = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = cf_listener.accept().await else {
                break;
            };
            let fp_resp = fp_resp.clone();
            let dep_files_resp = dep_files_resp.clone();
            let dep_payload = dep_payload.clone();
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let req = line.split(['?', ' ']).take(2).collect::<Vec<_>>().join(" ");
                let mut len = 0;
                loop {
                    line.clear();
                    if stream.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                let _ = stream.read_exact(&mut body).await;
                let (ct, payload): (&str, &[u8]) = match req.as_str() {
                    "POST /curseforge/v1/fingerprints/432" => {
                        let parsed: Value = serde_json::from_slice(&body).unwrap();
                        assert!(
                            parsed["fingerprints"]
                                .as_array()
                                .unwrap()
                                .contains(&json!(root_fp))
                        );
                        ("application/json", fp_resp.as_bytes())
                    }
                    "GET /curseforge/v1/mods/2002/files" => {
                        ("application/json", dep_files_resp.as_bytes())
                    }
                    "GET /files/6/2/cf-dep.jar" => ("application/octet-stream", &dep_payload),
                    other => panic!("unexpected CF request: {other}"),
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(payload).await;
            });
        }
    });

    resolve_loopback_with_cf(&f.instance, "cf-root.jar", false, mr_port, cf_port)
        .await
        .unwrap();
    assert_eq!(
        f.files(),
        BTreeMap::from([
            ("cf-root.jar".into(), "cf-root-jar".into()),
            ("cf-dep.jar".into(), "cf-dep-jar".into()),
        ])
    );

    mr_server.abort();
    cf_server.abort();
}
