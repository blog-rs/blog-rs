//! 初始化引导状态仓储。
//!
//! 「只允许初始化一次」的**真正保证在数据库**，不是靠应用层判断：
//!
//! 1. `bootstrap_state` 是单行表，且 `UPDATE ... WHERE NOT setup_completed` 是原子的——
//!    两个并发请求里只有一个能把它从 false 改成 true；
//! 2. `users` 上有 `UNIQUE (group_key) WHERE group_key = 'root'` 部分唯一索引，
//!    即使前一条被绕过，也不可能出现两个 root。
//!
//! 上层的 Valkey `SET NX` 只是减少无谓竞争的加速手段，不是正确性依赖。

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::{RepoError, map_sqlx};

/// 初始化状态。
#[derive(Debug, Clone, Copy)]
pub struct BootstrapStatus {
    /// 是否已完成初始化。
    pub setup_completed: bool,
    /// 完成时间。
    pub completed_at: Option<DateTime<Utc>>,
}

/// 读取初始化状态。
///
/// # Errors
/// 数据库错误；或 `bootstrap_state` 单行缺失（迁移未跑，属于严重不一致）。
pub async fn status(pool: &PgPool) -> Result<BootstrapStatus, RepoError> {
    let row = sqlx::query("SELECT setup_completed, completed_at FROM bootstrap_state WHERE id")
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx)?;

    // 单行表由迁移预置；查不到说明迁移没跑或被人删了，这必须显式报错而不是当成"未初始化"
    let Some(row) = row else {
        return Err(RepoError::Database(sqlx::Error::RowNotFound));
    };

    Ok(BootstrapStatus {
        setup_completed: row.get("setup_completed"),
        completed_at: row.get("completed_at"),
    })
}

pub(crate) async fn lock_status(conn: &mut PgConnection) -> Result<bool, RepoError> {
    sqlx::query_scalar("SELECT setup_completed FROM bootstrap_state WHERE id FOR UPDATE")
        .fetch_one(conn)
        .await
        .map_err(map_sqlx)
}

/// 在事务里把状态从「未完成」原子地翻成「已完成」。
///
/// 返回 `true` 表示本次调用完成了翻转；`false` 表示已经被别人完成了
/// （调用方应当回滚并返回 409）。
///
/// # Errors
/// 数据库错误。
pub async fn try_complete(conn: &mut PgConnection, completed_by: Uuid) -> Result<bool, RepoError> {
    let affected = sqlx::query(
        r"
        UPDATE bootstrap_state
        SET setup_completed = true,
              completed_at   = now(),
              completed_by   = $1
        WHERE id AND NOT setup_completed
        ",
    )
    .bind(completed_by)
    .execute(conn)
    .await
    .map_err(map_sqlx)?
    .rows_affected();

    Ok(affected == 1)
}

/// 回退初始化状态（**仅供 break-glass 与测试**）。
///
/// 规格书 §9.5 说重新开放初始化必须由运维手动改数据库并重启。
/// 这个函数就是那条路径的实现，不应该被任何 HTTP 端点调用。
///
/// # Errors
/// 数据库错误。
pub async fn force_reset(pool: &PgPool) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE bootstrap_state SET setup_completed = false, completed_at = NULL, completed_by = NULL WHERE id",
    )
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 记录令牌轮转时刻（便于运维核对轮转是否在跑）。
///
/// # Errors
/// 数据库错误。
pub async fn touch_token_rotation(pool: &PgPool) -> Result<(), RepoError> {
    sqlx::query("UPDATE bootstrap_state SET token_rotated_at = now() WHERE id")
        .execute(pool)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}
