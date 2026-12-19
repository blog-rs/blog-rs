use sqlx::{PgConnection, PgExecutor, PgPool};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// Invalidate every previously issued access token for this user.
///
/// The access-token middleware compares the JWT's `sv` claim with this column;
/// refresh-token rotation compares the version stored with the refresh token as
/// well, so old refresh tokens cannot mint a fresh session either.
///
/// # Errors
/// Database errors.
pub async fn bump_session_version(db: impl PgExecutor<'_>, user_id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE users SET session_version = session_version + 1 WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(user_id)
    .execute(db)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// Revoke the compromised generation exactly once, even on concurrent replays.
///
/// # Errors
/// Database errors.
pub async fn revoke_session_version(
    conn: &mut PgConnection,
    user_id: Uuid,
    version: i64,
) -> Result<bool, RepoError> {
    let result = sqlx::query("UPDATE users SET session_version = session_version + 1 WHERE id = $1 AND session_version = $2 AND deleted_at IS NULL")
        .bind(user_id).bind(version).execute(conn).await.map_err(map_sqlx)?;
    Ok(result.rows_affected() == 1)
}

/// Replace a password hash and invalidate existing sessions atomically.
///
/// # Errors
/// Database errors.
pub async fn update_password(
    conn: &mut PgConnection,
    user_id: Uuid,
    hash: &str,
) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE users SET password_hash = $2, session_version = session_version + 1 \
         WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(user_id)
    .bind(hash)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 记录一次成功登录。
///
/// # Errors
/// 数据库错误。
pub async fn touch_last_login(pool: &PgPool, user_id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}
