//! Read and persist lifecycle data in Valkey and on disk.

use super::{CACHE_TTL, CachedCycles, Cycle, Product};
use crate::kv::KvStore;
use chrono::{DateTime, Utc};

pub(super) async fn persist_cache(
    kv: &dyn KvStore,
    key: &str,
    path: &std::path::Path,
    product: Product,
    cache: &CachedCycles,
) {
    if let Ok(serialized) = serde_json::to_string(cache) {
        let (remote, local) = tokio::join!(
            kv.set_ex(key, &serialized, CACHE_TTL),
            write_cache(path, &serialized)
        );
        if let Err(error) = remote {
            tracing::warn!(%error, eol.product = product.name(), "could not cache lifecycle data in Valkey");
        }
        if let Err(error) = local {
            tracing::warn!(%error, eol.product = product.name(), "could not cache lifecycle data on disk");
        }
    }
}

/// `use_disk = false` 时只读 Valkey：缓存键丢失即回源，避免展示过期数据。
/// 磁盘副本只在严格模式允许陈旧缓存时作为回源失败后的兜底。
pub(super) async fn read_cache(
    kv: &dyn KvStore,
    key: &str,
    path: &std::path::Path,
    now: DateTime<Utc>,
    use_disk: bool,
) -> Option<Vec<Cycle>> {
    let decode = |value: &str| {
        serde_json::from_str::<CachedCycles>(value)
            .ok()
            .filter(|cache| cache.current(now))
            .map(|cache| cache.cycles)
    };
    if let Ok(Some(cached)) = kv.get(key).await
        && let Some(cycles) = decode(&cached)
    {
        return Some(cycles);
    }
    if !use_disk {
        return None;
    }
    tokio::fs::read_to_string(path)
        .await
        .ok()
        .and_then(|value| decode(&value))
}

pub(super) async fn write_cache(path: &std::path::Path, serialized: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    tokio::fs::write(&temporary, serialized).await?;
    if let Err(error) = tokio::fs::rename(&temporary, path).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error);
    }
    Ok(())
}
