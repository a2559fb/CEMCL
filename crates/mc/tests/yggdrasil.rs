//! Yggdrasil / authlib-injector 外置登录与启动参数注入测试

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use mc::{
    MCInstallation, MCType,
    account::{
        Account, AccountType,
        auth::AuthError,
        yggdrasil::{account_from_session, authenticate, normalize_server_url, refresh, validate},
    },
    launch::{LaunchOptions, get_launch_command_with_options},
};
use serde_json::json;
use std::fs::{create_dir_all, write};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> (String, String) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = socket.read(&mut tmp).await.unwrap();
        if n == 0 {
            return (String::new(), String::new());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_length {
        let n = socket.read(&mut tmp).await.unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[header_end..]).to_string();
    (headers, body)
}

async fn start_mock_yggdrasil() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let server_base = base.clone();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let base = server_base.clone();
            tokio::spawn(async move {
                let (headers, body) = read_http_request(&mut socket).await;
                let first_line = headers.lines().next().unwrap_or_default();
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or_default();
                let path = parts.next().unwrap_or_default();
                let response = match (method, path) {
                    ("GET", "/") => {
                        let ali = format!("{base}/api/yggdrasil");
                        format!(
                            "HTTP/1.1 200 OK\r\nX-Authlib-Injector-API-Location: {ali}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    }
                    ("GET", "/api/yggdrasil") => {
                        let meta = r#"{"meta":{"serverName":"MockServer"}}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{meta}",
                            meta.len()
                        )
                    }
                    ("POST", "/api/yggdrasil/authserver/authenticate") => {
                        let req: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or_default();
                        let user = req["username"].as_str().unwrap_or_default();
                        let pass = req["password"].as_str().unwrap_or_default();
                        if pass != "correct-password" {
                            let err = r#"{"error":"ForbiddenOperationException","errorMessage":"Invalid credentials"}"#;
                            format!(
                                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err}",
                                err.len()
                            )
                        } else if user == "multi@example.com" {
                            let res = json!({
                                "accessToken": "tok-multi",
                                "clientToken": req["clientToken"],
                                "availableProfiles": [
                                    {"id": "11111111111111111111111111111111", "name": "Alpha"},
                                    {"id": "22222222222222222222222222222222", "name": "Beta"}
                                ]
                            })
                            .to_string();
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{res}",
                                res.len()
                            )
                        } else {
                            let res = json!({
                                "accessToken": "tok-single",
                                "clientToken": req["clientToken"],
                                "selectedProfile": {"id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "name": "Hero"},
                                "availableProfiles": [{"id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "name": "Hero"}]
                            })
                            .to_string();
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{res}",
                                res.len()
                            )
                        }
                    }
                    ("POST", "/api/yggdrasil/authserver/validate") => {
                        let req: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or_default();
                        if req["accessToken"].as_str() == Some("valid-tok") {
                            "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                        } else {
                            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                        }
                    }
                    ("POST", "/api/yggdrasil/authserver/refresh") => {
                        let req: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or_default();
                        let res = json!({
                            "accessToken": "refreshed-tok",
                            "clientToken": req["clientToken"],
                            "selectedProfile": {"id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "name": "Hero"}
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{res}",
                            res.len()
                        )
                    }
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string(),
                };
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (base, handle)
}

#[test]
fn normalize_server_url_handles_schemes_and_invalid_inputs() {
    assert_eq!(
        normalize_server_url("skin.example.com/api/yggdrasil/").unwrap(),
        "https://skin.example.com/api/yggdrasil"
    );
    assert_eq!(
        normalize_server_url("http://127.0.0.1:8080/").unwrap(),
        "http://127.0.0.1:8080"
    );
    assert!(matches!(
        normalize_server_url(""),
        Err(AuthError::InvalidServerUrl)
    ));
    assert!(matches!(
        normalize_server_url("ftp://example.com"),
        Err(AuthError::InvalidServerUrl)
    ));
}

#[tokio::test]
async fn yggdrasil_ali_auth_validate_refresh_and_launch_args() {
    let (base, server) = start_mock_yggdrasil().await;

    // Single profile login follows ALI header and prefetches metadata
    let session = authenticate(&base, "single@example.com", "correct-password")
        .await
        .unwrap();
    assert_eq!(session.api_root, format!("{base}/api/yggdrasil"));
    let expected_meta = BASE64.encode(br#"{"meta":{"serverName":"MockServer"}}"#);
    assert_eq!(session.prefetched_metadata, expected_meta);
    let profile = session.selected_profile.clone().unwrap();
    assert_eq!(profile.name, "Hero");
    let account = account_from_session(&session, &profile);
    assert_eq!(account.account_type, AccountType::AuthlibInjector);

    // Multiple profiles return selected_profile = None
    let multi = authenticate(&base, "multi@example.com", "correct-password")
        .await
        .unwrap();
    assert!(multi.selected_profile.is_none());
    assert_eq!(multi.available_profiles.len(), 2);

    // Wrong password yields InvalidCredentials
    let err = authenticate(&base, "single@example.com", "wrong")
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::InvalidCredentials));

    // Validate & refresh
    assert!(validate(&session.api_root, "valid-tok", "c").await.unwrap());
    assert!(!validate(&session.api_root, "expired", "c").await.unwrap());
    let (new_tok, new_client, new_profile) =
        refresh(&session.api_root, "expired", "c", Some(&profile))
            .await
            .unwrap();
    assert_eq!(new_tok, "refreshed-tok");
    assert_eq!(new_client, "c");
    assert_eq!(new_profile.unwrap().name, "Hero");

    // Launch command injects -javaagent, side, prefetched metadata, and --userType mojang
    let root = std::env::temp_dir().join(format!("cemcl-ygg-launch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let ver_dir = root.join("versions/1.21.1");
    let idx_dir = root.join("assets/indexes");
    create_dir_all(&ver_dir).unwrap();
    create_dir_all(&idx_dir).unwrap();
    write(idx_dir.join("17.json"), r#"{"objects":{}}"#).unwrap();
    write(ver_dir.join("1.21.1.jar"), b"jar").unwrap();
    write(
        ver_dir.join("1.21.1.json"),
        json!({
            "id": "1.21.1",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "assetIndex": {"id": "17", "url": "https://example.invalid/17.json"},
            "downloads": {"client": {"url": "https://example.invalid/client.jar"}},
            "libraries": [],
            "arguments": {
                "jvm": ["${authlib_injector_param}", "-cp", "${classpath}"],
                "game": ["--username", "${auth_player_name}", "--userType", "${user_type}"]
            }
        })
        .to_string(),
    )
    .unwrap();
    let game = MCInstallation {
        instance_id: None,
        loader_profile: None,
        icon: None,
        description: String::new(),
        game_args: vec![],
        game_type: MCType::Release,
        height: 480,
        java_index: None,
        jvm_args: vec![],
        separated: false,
        version: "1.21.1".into(),
        width: 854,
        wrapper: String::new(),
        xms: "512M".into(),
        xmx: "1G".into(),
    };
    let jar_path = root.join("authlib-injector.jar");
    write(&jar_path, b"agent").unwrap();
    let (cmd, _) = get_launch_command_with_options(
        &account,
        &game,
        &root,
        &LaunchOptions {
            mirrors: Default::default(),
            authlib_injector: Some(jar_path.clone()),
        },
    )
    .await
    .unwrap();
    assert!(cmd.contains(&format!(
        "-javaagent:{}={}",
        jar_path.display(),
        account.auth_server
    )));
    assert!(cmd.contains(&"-Dauthlibinjector.side=client".to_string()));
    assert!(cmd.contains(&format!(
        "-Dauthlibinjector.yggdrasil.prefetched={expected_meta}"
    )));
    assert!(cmd.contains(&"mojang".to_string()));
    assert!(!cmd.iter().any(|arg| arg.is_empty()));

    // Legacy account strips standalone ${authlib_injector_param} without leaving empty arg
    let legacy = Account::default();
    let (legacy_cmd, _) =
        get_launch_command_with_options(&legacy, &game, &root, &LaunchOptions::default())
            .await
            .unwrap();
    assert!(!legacy_cmd.iter().any(|arg| arg.is_empty()));

    let _ = std::fs::remove_dir_all(&root);
    server.abort();
}
