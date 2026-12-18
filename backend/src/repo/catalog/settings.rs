use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 一条站点设置。
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SettingRow {
    /// 键。
    pub key: String,
    /// JSON 值。
    pub value: Value,
}

/// Returns the configured site timezone, if present.
///
/// # Errors
/// Database errors.
pub async fn default_timezone(pool: &PgPool) -> Result<Option<String>, RepoError> {
    sqlx::query_scalar(
        "SELECT value #>> '{}' FROM site_settings WHERE key = 'site.default_timezone'",
    )
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)
    .map(Option::flatten)
}

/// Read and lock settings in a stable order before validating related values.
pub async fn settings_for_update(conn: &mut PgConnection) -> Result<Vec<SettingRow>, RepoError> {
    sqlx::query_as::<_, SettingRow>("SELECT key, value FROM site_settings ORDER BY key FOR UPDATE")
        .fetch_all(conn)
        .await
        .map_err(map_sqlx)
}

/// 全部设置。
///
/// # Errors
/// 数据库错误。
pub async fn list_settings(pool: &PgPool) -> Result<Vec<SettingRow>, RepoError> {
    let rows = sqlx::query("SELECT key, value FROM site_settings ORDER BY key")
        .fetch_all(pool)
        .await
        .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|row| SettingRow {
            key: row.get("key"),
            value: row.get("value"),
        })
        .collect())
}

/// 改一条设置。
///
/// # Errors
/// 数据库错误。
pub async fn update_setting(
    conn: &mut PgConnection,
    key: &str,
    value: &Value,
    updated_by: Uuid,
) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE site_settings SET value = $2, updated_by = $3, updated_at = now() WHERE key = $1",
    )
    .bind(key)
    .bind(value)
    .bind(updated_by)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 评论审批是否开启。缺行时当作关闭。
///
/// # Errors
/// 数据库错误。
pub async fn moderation_enabled<'e>(
    executor: impl sqlx::PgExecutor<'e>,
) -> Result<bool, RepoError> {
    let value: Option<Value> = sqlx::query_scalar(
        "SELECT value FROM site_settings WHERE key = 'comment.moderation_enabled'",
    )
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    Ok(value.is_some_and(|v| v.as_bool() == Some(true)))
}

/// 文章创建是否需要管理员审批（`content.post_requires_approval`）。
///
/// # Errors
/// 数据库错误。
pub async fn post_requires_approval<'e>(
    executor: impl sqlx::PgExecutor<'e>,
) -> Result<bool, RepoError> {
    let value: Option<Value> = sqlx::query_scalar(
        "SELECT value FROM site_settings WHERE key = 'content.post_requires_approval'",
    )
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    Ok(value.is_some_and(|v| v.as_bool() == Some(true)))
}

/// Read both settings in a single snapshot, tolerating legacy invalid values.
///
/// # Errors
/// Returns database errors.
pub async fn pagination_limits(pool: &PgPool) -> Result<(i64, i64), RepoError> {
    let rows = sqlx::query_as::<_, SettingRow>(
        "SELECT key, value FROM site_settings
         WHERE key IN ('content.default_page_size', 'content.max_page_size')",
    )
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    let size = |key: &str, fallback| {
        rows.iter()
            .find(|row| row.key == key)
            .and_then(|row| row.value.as_i64())
            .filter(|v| (1..=100).contains(v))
            .unwrap_or(fallback)
    };
    Ok((
        size("content.default_page_size", 20),
        size("content.max_page_size", 100),
    ))
}
