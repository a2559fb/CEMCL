//! Download assets

use serde_json::Value;
use std::collections::HashSet;
use std::fs::{create_dir_all, read_to_string};
use std::path::Path;

use super::{DownloadError, DownloadTask, needs_redownload_batch, remove_file_if_exists};

/// 下载assets
pub async fn download_assets(
    path: &Path,
    id: &str,
    mirror: &str,
) -> Result<Vec<DownloadTask>, DownloadError> {
    let assets_dir = path.join("assets");
    let index_path = assets_dir.join("indexes").join(format!("{id}.json"));
    let json = serde_json::from_str::<Value>(&read_to_string(&index_path)?)?;
    let objects = json["objects"]
        .as_object()
        .ok_or(DownloadError::DataInvalid)?;

    let obj_dir = assets_dir.join("objects");
    let mut candidates = Vec::with_capacity(objects.len());
    let mut check_items = Vec::with_capacity(objects.len());
    // 不同资产名可以引用同一个对象，按 hash 去重，避免多个任务写同一路径
    let mut scheduled = HashSet::with_capacity(objects.len());
    for node in objects.values() {
        let hash = node["hash"].as_str().ok_or(DownloadError::DataInvalid)?;
        if hash.len() < 2 {
            return Err(DownloadError::DataInvalid);
        }
        if !scheduled.insert(hash) {
            continue;
        }
        let save_path = obj_dir.join(&hash[0..2]).join(hash);
        check_items.push((save_path.clone(), Some(hash.to_string())));
        candidates.push((hash, save_path, node["size"].as_u64()));
    }

    let checks = needs_redownload_batch(check_items).await?;
    let mut tasks = Vec::new();
    for ((hash, save_path, size), needs) in candidates.into_iter().zip(checks) {
        if needs {
            remove_file_if_exists(&save_path)?;
            create_dir_all(obj_dir.join(&hash[0..2]))?;
            let url = format!("{mirror}/{}/{}", &hash[0..2], hash);
            let mut task = DownloadTask::new(url, save_path, Some(hash.to_string()), None, None);
            task.size = size;
            tasks.push(task);
        }
    }

    Ok(tasks)
}
