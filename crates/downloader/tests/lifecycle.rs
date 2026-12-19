//! 任务集生命周期：终态自动释放、多任务暂停/恢复与取消

use downloader::task::TaskInfo;
use downloader::taskset::TaskSetStatus;
use downloader::{Config, DownloadManager};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;

const BODY: &str = "hello world";
const BODY_SHA1: &str = "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cemcl-dl-lifecycle-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn serve(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn completed_taskset_is_released_after_broadcast() {
    let dir = temp_dir("release");
    let server = serve(BODY);

    let manager = DownloadManager::new(Config {
        concurrency: 2,
        ..Default::default()
    });
    let mut rx = manager.subscribe();

    let tasks: Vec<TaskInfo> = (0..6)
        .map(|i| {
            TaskInfo::new(
                format!("{server}/f{i}"),
                dir.join(format!("f{i}.bin")),
                Some(BODY_SHA1.to_string()),
                None,
                None,
                None,
                None,
                None,
            )
        })
        .collect();

    manager.add_taskset("batch".to_string(), tasks);
    assert_eq!(manager.active_taskset_count(), 1);

    let handle = manager.start_taskset("batch".to_string()).unwrap();
    handle.await.unwrap().unwrap();

    // 等广播线程送出终态并清理任务集
    let terminal = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let info = rx.recv().await.unwrap();
            if info.id == "batch" && matches!(info.status_by_number, TaskSetStatus::Completed(6)) {
                return info;
            }
        }
    })
    .await
    .expect("timed out waiting for Completed broadcast");

    assert_eq!(
        terminal.progress,
        (BODY.len() as u64 * 6, BODY.len() as u64 * 6)
    );

    // 给广播循环释放锁的一点时间
    tokio::time::timeout(Duration::from_secs(1), async {
        while manager.active_taskset_count() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("completed taskset should be removed from DownloadManager");

    for i in 0..6 {
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("f{i}.bin"))).unwrap(),
            BODY
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn paused_before_start_can_resume_and_cancel_releases() {
    let dir = temp_dir("pause-resume-cancel");
    let server = serve(BODY);

    let manager = DownloadManager::new(Config {
        concurrency: 2,
        ..Default::default()
    });
    let mut rx = manager.subscribe();

    let tasks = vec![
        TaskInfo::new(
            format!("{server}/a"),
            dir.join("a.bin"),
            Some(BODY_SHA1.to_string()),
            None,
            None,
            None,
            None,
            None,
        ),
        TaskInfo::new(
            format!("{server}/b"),
            dir.join("b.bin"),
            Some(BODY_SHA1.to_string()),
            None,
            None,
            None,
            None,
            None,
        ),
    ];

    manager.add_taskset("resumable".to_string(), tasks);
    manager
        .pause_taskset("resumable".to_string())
        .await
        .unwrap()
        .unwrap();
    manager
        .resume_taskset("resumable".to_string())
        .await
        .unwrap()
        .unwrap();

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let info = rx.recv().await.unwrap();
            if info.id == "resumable"
                && matches!(info.status_by_number, TaskSetStatus::Completed(2))
            {
                break;
            }
        }
    })
    .await
    .expect("resumed taskset should complete");

    // 取消尚未启动的任务集也应进入终态并释放
    let cancel_tasks = vec![TaskInfo::new(
        format!("{server}/c"),
        dir.join("c.bin"),
        None,
        None,
        None,
        None,
        None,
        None,
    )];
    manager.add_taskset("cancelled".to_string(), cancel_tasks);
    manager
        .cancel_taskset("cancelled".to_string())
        .await
        .unwrap()
        .unwrap();

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let info = rx.recv().await.unwrap();
            if info.id == "cancelled" && matches!(info.status, TaskSetStatus::Cancelled) {
                break;
            }
        }
    })
    .await
    .expect("cancelled taskset should broadcast Cancelled");

    tokio::time::timeout(Duration::from_secs(1), async {
        while manager.active_taskset_count() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cancelled taskset should be removed from DownloadManager");

    let _ = std::fs::remove_dir_all(&dir);
}
