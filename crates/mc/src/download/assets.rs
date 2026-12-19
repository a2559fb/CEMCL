//! Download assets

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use std::collections::HashSet;
use std::fmt;
use std::fs::{File, create_dir_all};
use std::io::BufReader;
use std::path::Path;

use super::{DownloadError, DownloadTask, needs_redownload_batch, remove_file_if_exists};

#[derive(Deserialize)]
struct AssetEntry {
    hash: String,
    size: Option<u64>,
}

struct DeduplicatedAssets(Vec<(String, Option<u64>)>);

impl<'de> Deserialize<'de> for DeduplicatedAssets {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AssetsMapVisitor;

        impl<'de> Visitor<'de> for AssetsMapVisitor {
            type Value = DeduplicatedAssets;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map of asset names to {hash, size} objects")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let cap = map.size_hint().unwrap_or(0);
                let mut seen = HashSet::with_capacity(cap);
                let mut entries = Vec::with_capacity(cap);
                // 跳过资源路径 key（如 "minecraft/sounds/..."），只提取并按 hash 去重
                while let Some((_, entry)) = map.next_entry::<IgnoredAny, AssetEntry>()? {
                    if seen.insert(entry.hash.clone()) {
                        entries.push((entry.hash, entry.size));
                    }
                }
                Ok(DeduplicatedAssets(entries))
            }
        }

        deserializer.deserialize_map(AssetsMapVisitor)
    }
}

#[derive(Deserialize)]
struct AssetIndex {
    objects: DeduplicatedAssets,
}

/// 下载assets
pub async fn download_assets(
    path: &Path,
    id: &str,
    mirror: &str,
) -> Result<Vec<DownloadTask>, DownloadError> {
    let assets_dir = path.join("assets");
    let index_path = assets_dir.join("indexes").join(format!("{id}.json"));
    let reader = BufReader::new(File::open(&index_path)?);
    let index: AssetIndex = serde_json::from_reader(reader)?;
    let entries = index.objects.0;

    let obj_dir = assets_dir.join("objects");
    let mut candidates = Vec::with_capacity(entries.len());
    let mut check_items = Vec::with_capacity(entries.len());
    for (hash, size) in entries {
        if hash.len() < 2 {
            return Err(DownloadError::DataInvalid);
        }
        let save_path = obj_dir.join(&hash[0..2]).join(&hash);
        check_items.push((save_path.clone(), Some(hash.clone())));
        candidates.push((hash, save_path, size));
    }

    let checks = needs_redownload_batch(check_items).await?;
    let mut tasks = Vec::new();
    for ((hash, save_path, size), needs) in candidates.into_iter().zip(checks) {
        if needs {
            remove_file_if_exists(&save_path)?;
            create_dir_all(obj_dir.join(&hash[0..2]))?;
            let url = format!("{mirror}/{}/{}", &hash[0..2], hash);
            let mut task = DownloadTask::new(url, save_path, Some(hash), None, None);
            task.size = size;
            tasks.push(task);
        }
    }

    Ok(tasks)
}
