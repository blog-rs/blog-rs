//! 外部依赖的连接与就绪探测。
//!
//! 单独成模块的原因：`main.rs`（启动失败以退出码 4 结束）与 `/readyz` 处理器
//! 需要**同一份**探测逻辑，避免两处判断漂移。

use std::time::Duration;

use sqlx::{PgPool, postgres::PgPoolOptions};

use crate::config::{DatabaseConfig, ValkeyConfig};

/// 建立 PostgreSQL 连接池。
///
/// # Errors
/// 连接串非法、账号无权限或数据库不可达时返回错误。
pub async fn connect_db(config: &DatabaseConfig) -> anyhow::Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(config.max_connections)
        .min_connections(config.min_connections)
        .acquire_timeout(Duration::from_secs(config.acquire_timeout_secs))
        .test_before_acquire(true)
        .connect(config.url.expose())
        .await
        .map_err(|e| anyhow::anyhow!("failed to connect to PostgreSQL: {e}"))?;

    Ok(pool)
}

/// 建立 Valkey 连接管理器（内部自动重连，可安全克隆到并发任务）。
///
/// # Errors
/// 连接串非法或 Valkey 不可达时返回错误。
pub async fn connect_valkey(
    config: &ValkeyConfig,
) -> anyhow::Result<redis::aio::ConnectionManager> {
    let client = redis::Client::open(config.url.expose())
        .map_err(|e| anyhow::anyhow!("invalid Valkey connection string: {e}"))?;

    let mut manager = redis::aio::ConnectionManager::new(client)
        .await
        .map_err(|e| anyhow::anyhow!("failed to connect to Valkey: {e}"))?;

    // 显式 PING 一次：ConnectionManager 建立时可能只是惰性建连。
    redis::cmd("PING")
        .query_async::<String>(&mut manager)
        .await
        .map_err(|e| anyhow::anyhow!("Valkey PING failed: {e}"))?;

    Ok(manager)
}

/// 探测 PostgreSQL 是否可用（`/readyz` 使用）。
///
/// 返回 `Err` 时携带的原因**只用于日志与内部指标**，不会返回给客户端。
pub async fn probe_db(pool: &PgPool) -> Result<(), String> {
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(pool)
        .await
    {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("postgresql: {e}")),
    }
}

/// 探测 Valkey 是否可用（`/readyz` 使用）。
pub async fn probe_valkey(manager: &redis::aio::ConnectionManager) -> Result<(), String> {
    let mut conn = manager.clone();
    match redis::cmd("PING").query_async::<String>(&mut conn).await {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("valkey: {e}")),
    }
}
