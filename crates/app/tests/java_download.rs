//! 自动下载 Java 单元测试与回环集成测试

use app::java_download::{
    JavaReleaseAsset, download_and_install_java, fetch_adoptium_asset_from, fetch_zulu_asset_from,
    target_download_major,
};
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn build_tar_gz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let gz = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(gz);
    for (path, data, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(*mode);
        header.set_cksum();
        builder.append_data(&mut header, *path, *data).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn build_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let buf = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(buf);
    for (path, data, mode) in entries {
        let options = zip::write::SimpleFileOptions::default().unix_permissions(*mode);
        zip.start_file(*path, options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

async fn start_server(
    handler: impl Fn(String) -> (String, String, Vec<u8>) + Send + Sync + 'static,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let (status, ctype, body) = handler(target);
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            });
        }
    });
    (format!("http://{addr}"), task)
}

#[test]
fn target_major_maps_to_lts() {
    assert_eq!(target_download_major(8), 8);
    assert_eq!(target_download_major(7), 8);
    assert_eq!(target_download_major(16), 17);
    assert_eq!(target_download_major(17), 17);
    assert_eq!(target_download_major(21), 21);
    assert_eq!(target_download_major(25), 21);
}

#[tokio::test]
async fn fetch_adoptium_falls_back_to_jdk_and_zulu_parses_metadata() {
    let (base, server) = start_server(|path| {
        if path.contains("/v3/assets/latest/21/") && path.contains("image_type=jre") {
            return ("404 Not Found".into(), "application/json".into(), b"[]".to_vec());
        }
        if path.contains("/v3/assets/latest/21/") && path.contains("image_type=jdk") {
            let body = r#"[{"binary":{"package":{"link":"http://example.invalid/jdk.tar.gz","checksum":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","name":"jdk21.tar.gz"}},"version":{"openjdk_version":"21.0.5+11"}}]"#;
            return ("200 OK".into(), "application/json".into(), body.as_bytes().to_vec());
        }
        if path.contains("/metadata/v1/zulu/packages/") && path.contains("java_package_type=jre") {
            let body = r#"[{"download_url":"http://example.invalid/zulu.tar.gz","sha256_hash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","name":"zulu17.tar.gz","java_version":[17,0,12]}]"#;
            return ("200 OK".into(), "application/json".into(), body.as_bytes().to_vec());
        }
        ("404 Not Found".into(), "text/plain".into(), Vec::new())
    })
    .await;

    let adoptium = fetch_adoptium_asset_from(&base, 21, "linux", "x64")
        .await
        .unwrap();
    assert_eq!(adoptium.filename, "jdk21.tar.gz");
    assert_eq!(adoptium.version, "21.0.5+11");

    let zulu = fetch_zulu_asset_from(&base, 17, "linux", "x64", "tar.gz")
        .await
        .unwrap();
    assert_eq!(zulu.filename, "zulu17.tar.gz");
    assert_eq!(zulu.version, "17.0.12");

    server.abort();
}

#[tokio::test]
async fn install_tar_gz_zip_macos_layout_sha256_and_zip_slip_rejection() {
    let exe_rel = if cfg!(windows) {
        "bin/java.exe"
    } else {
        "bin/java"
    };
    let release = br#"JAVA_VERSION="21.0.5""#;
    let fake_bin = b"#!/bin/sh\n";
    let tar_bytes = build_tar_gz(&[
        ("jdk-21/release", release, 0o644),
        (&format!("jdk-21/{exe_rel}"), fake_bin, 0o755),
    ]);
    let zip_bytes = build_zip(&[
        ("zulu.jdk/Contents/Home/release", release, 0o644),
        (
            &format!("zulu.jdk/Contents/Home/{exe_rel}"),
            fake_bin,
            0o755,
        ),
    ]);
    let bad_zip = build_zip(&[("../evil.txt", b"oops", 0o644)]);

    let tar_sha = sha256_hex(&tar_bytes);
    let zip_sha = sha256_hex(&zip_bytes);

    let tar_clone = tar_bytes.clone();
    let zip_clone = zip_bytes.clone();
    let bad_clone = bad_zip.clone();
    let (base, server) = start_server(move |path| match path.as_str() {
        "/jdk21.tar.gz" => (
            "200 OK".into(),
            "application/gzip".into(),
            tar_clone.clone(),
        ),
        "/zulu21.zip" => ("200 OK".into(), "application/zip".into(), zip_clone.clone()),
        "/evil.zip" => ("200 OK".into(), "application/zip".into(), bad_clone.clone()),
        _ => ("404 Not Found".into(), "text/plain".into(), Vec::new()),
    })
    .await;

    let temp = tempfile::tempdir().unwrap();
    let runtimes = temp.path().join("runtimes");
    let progress = Arc::new(Mutex::new(Vec::new()));
    let progress_cb = progress.clone();
    let home = download_and_install_java(
        &JavaReleaseAsset {
            url: format!("{base}/jdk21.tar.gz"),
            sha256: Some(tar_sha),
            filename: "jdk21.tar.gz".into(),
            version: "21.0.5".into(),
        },
        &runtimes,
        move |p| progress_cb.lock().unwrap().push(p),
    )
    .await
    .unwrap();
    assert!(home.join("release").is_file());
    assert!(home.join(exe_rel).is_file());
    assert_eq!(progress.lock().unwrap().last().copied(), Some(1.0));
    let info = java::java::JavaInstallation::new(home).unwrap();
    assert_eq!(info.get_version().feature(), 21);

    // macOS Contents/Home zip layout
    let mac_home = download_and_install_java(
        &JavaReleaseAsset {
            url: format!("{base}/zulu21.zip"),
            sha256: Some(zip_sha),
            filename: "zulu21.zip".into(),
            version: "21.0.5".into(),
        },
        &runtimes,
        |_| {},
    )
    .await
    .unwrap();
    assert!(mac_home.ends_with("Contents/Home") || mac_home.ends_with("Contents\\Home"));

    // SHA-256 mismatch fails and cleans up
    let err = download_and_install_java(
        &JavaReleaseAsset {
            url: format!("{base}/jdk21.tar.gz"),
            sha256: Some("0".repeat(64)),
            filename: "badhash.tar.gz".into(),
            version: "21.0.5".into(),
        },
        &runtimes,
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("SHA-256"));
    assert!(!runtimes.join("badhash").exists());

    // Zip-Slip path traversal is rejected
    let err = download_and_install_java(
        &JavaReleaseAsset {
            url: format!("{base}/evil.zip"),
            sha256: None,
            filename: "evil.zip".into(),
            version: "21.0.5".into(),
        },
        &runtimes,
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("traversal"));
    assert!(!temp.path().join("evil.txt").exists());
    let _ = fs::remove_dir_all(&runtimes);

    server.abort();
}
