use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 封禁账号：`until = None` 表示永久封禁。
///
/// # Errors
/// 数据库错误。
pub async fn set_ban(
    conn: &mut PgConnection,
    user_id: Uuid,
    reason: Option<&str>,
    until: Option<DateTime<Utc>>,
    actor_id: Uuid,
) -> Result<(), RepoError> {
    sqlx::query(
        "INSERT INTO user_bans (user_id, reason, banned_until, created_by)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) WHERE lifted_at IS NULL
         DO UPDATE SET reason = EXCLUDED.reason, banned_until = EXCLUDED.banned_until",
    )
    .bind(user_id)
    .bind(reason)
    .bind(until)
    .bind(actor_id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    sqlx::query(
        "UPDATE users SET status = 'banned', session_version = session_version + 1 WHERE id = $1",
    )
    .bind(user_id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 解除封禁。
///
/// # Errors
/// 数据库错误。
pub async fn unban(
    conn: &mut PgConnection,
    user_id: Uuid,
    actor_id: Uuid,
) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE user_bans SET lifted_at = now(), lifted_by = $2
         WHERE user_id = $1 AND lifted_at IS NULL",
    )
    .bind(user_id)
    .bind(actor_id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    sqlx::query("UPDATE users SET status = 'active' WHERE id = $1")
        .bind(user_id)
        .execute(conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 到期的封禁按正常账号处理（关闭记录并恢复状态）。返回是否发生了清理。
///
/// # Errors
/// 数据库错误。
pub async fn clear_expired_ban(pool: &PgPool, user_id: Uuid) -> Result<bool, RepoError> {
    let lifted = sqlx::query(
        "UPDATE user_bans SET lifted_at = now()
         WHERE user_id = $1 AND lifted_at IS NULL
           AND banned_until IS NOT NULL AND banned_until <= now()",
    )
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    if lifted.rows_affected() == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE users u SET status = 'active'
         WHERE u.id = $1 AND NOT EXISTS (
             SELECT 1 FROM user_bans b
             WHERE b.user_id = u.id AND b.lifted_at IS NULL
               AND (b.banned_until IS NULL OR b.banned_until > now())
         )",
    )
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(true)
}
