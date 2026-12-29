//! 原生文件与目录选择对话框封装（异步，不阻塞 UI 或主运行时）

use frontend::BrowseTarget;
use std::path::PathBuf;

pub async fn pick_path(target: &BrowseTarget, initial_dir: Option<PathBuf>) -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new();
    if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    match target {
        BrowseTarget::GamePath | BrowseTarget::JavaHome => {
            dialog.pick_folder().await.map(|h| h.path().to_path_buf())
        }
        BrowseTarget::InstanceIcon(_) => dialog
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "svg"])
            .pick_file()
            .await
            .map(|h| h.path().to_path_buf()),
        BrowseTarget::ImportModpack => dialog
            .add_filter("Modpacks", &["mrpack", "zip"])
            .pick_file()
            .await
            .map(|h| h.path().to_path_buf()),
        BrowseTarget::ExportGameLog => dialog
            .add_filter("Log files", &["log", "txt"])
            .set_file_name("minecraft.log")
            .save_file()
            .await
            .map(|h| h.path().to_path_buf()),
    }
}
