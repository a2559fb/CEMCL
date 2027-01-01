#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use app::{java::detect_path_java, runtime::AppRuntime};
use frontend::AppWindow;
use log::error;

// 桌面启动器的异步负载以少量网络 I/O 为主，限制 worker 线程数可避免在高核数机器上
// 创建过多空闲线程及分配器线程本地 arena。
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    // initialize
    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .init();

    if let Some(mut path) = std::env::home_dir() {
        let cemcl_path = path.join(".cemcl");
        if !cemcl_path.exists() {
            if let Err(e) = std::fs::create_dir(&cemcl_path) {
                error!("Failed to create directory. Reason: {e}.");
            } else {
                path = cemcl_path;
            }
        } else {
            path = cemcl_path;
        }

        if let Err(e) = std::env::set_current_dir(&path) {
            error!("Failed to set current directory. Reason: {e}.");
        }
    } else {
        error!("Failed to get home directory.");
    }

    // 只读探测与窗口初始化并行，关闭时由 Tokio 取消尚未完成的探测。
    let path_java = tokio::spawn(async {
        let path = std::env::var_os("PATH")?;
        detect_path_java(&path).await
    });
    let mut app_window = AppWindow::new().unwrap();
    let update_sender = app_window.get_update_sender();
    let err_sender = update_sender.clone();
    let cmd_receiver = app_window.take_cmd_receiver().unwrap();

    tokio::spawn(async move {
        // 读取配置、检测 Java 等较慢的初始化放到后台，窗口先显示出来
        let path_java = path_java.await.unwrap_or_else(|e| {
            log::warn!("Failed to probe Java on PATH: {e}");
            None
        });
        let rt = tokio::task::spawn_blocking(move || {
            AppRuntime::new(update_sender, cmd_receiver, path_java).map_err(|e| e.to_string())
        })
        .await;
        let mut rt = match rt {
            Ok(Ok(rt)) => rt,
            Ok(Err(e)) => {
                error!("Failed to initialize: {e}");
                let _ = err_sender.send(frontend::UIUpdate::ShowMsgBox(
                    frontend::MsgID::InitFailed,
                    e,
                ));
                return;
            }
            Err(e) => {
                error!("Failed to initialize: {e}");
                let _ = err_sender.send(frontend::UIUpdate::ShowMsgBox(
                    frontend::MsgID::InitFailed,
                    e.to_string(),
                ));
                return;
            }
        };
        if let Err(e) = rt.run().await {
            error!("{e}");
            let (msgid, detail) = e.ui_msg();
            let _ = err_sender.send(frontend::UIUpdate::ShowMsgBox(msgid, detail));
        }
    });

    app_window.run().unwrap();
}
