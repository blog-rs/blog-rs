use sqlx::{PgConnection, PgExecutor, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 个人权限覆盖。
#[derive(Debug, Clone)]
pub struct OverrideRow {
    /// 权限点。
    pub permission: String,
    /// `allow` 或 `deny`。
    pub effect: String,
    /// 原因。
    pub reason: String,
}

/// 读取个人覆盖。
///
/// # Errors
/// 数据库错误。
pub async fn user_overrides(
    db: impl PgExecutor<'_>,
    user_id: Uuid,
) -> Result<Vec<OverrideRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT permission, effect::text AS effect, reason
        FROM user_permission_overrides
        WHERE user_id = $1
        ORDER BY permission
        ",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|row| OverrideRow {
            permission: row.get("permission"),
            effect: row.get("effect"),
            reason: row.get("reason"),
        })
        .collect())
}

/// 替换个人覆盖。
///
/// # Errors
/// 数据库错误。
pub async fn replace_overrides(
    conn: &mut PgConnection,
    user_id: Uuid,
    granted_by: Uuid,
    rows: &[(String, String, String)],
) -> Result<(), RepoError> {
    sqlx::query("DELETE FROM user_permission_overrides WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    for (permission, effect, reason) in rows {
        sqlx::query(
            r"
            INSERT INTO user_permission_overrides (user_id, permission, effect, reason, granted_by)
            VALUES ($1, $2, $3::perm_effect, $4, $5)
            ",
        )
        .bind(user_id)
        .bind(permission)
        .bind(effect)
        .bind(reason)
        .bind(granted_by)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    }
    Ok(())
}
