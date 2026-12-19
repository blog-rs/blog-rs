use sqlx::{PgExecutor, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 作者摘要。
#[derive(Debug, Clone)]
pub struct AuthorRef {
    /// 用户 id。
    pub id: Uuid,
    /// 用户名。
    pub username: String,
    /// 展示名。
    pub display_name: String,
    /// 头像。
    pub avatar_url: Option<String>,
}

/// 批量取作者。缺失的 id 会被跳过。
///
/// # Errors
/// 数据库错误。
pub async fn authors_by_ids(pool: &PgPool, ids: &[Uuid]) -> Result<Vec<AuthorRef>, RepoError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        r"
        SELECT id, username::text AS username, display_name, avatar_url
        FROM users
        WHERE id = ANY($1) AND deleted_at IS NULL
        ",
    )
    .bind(ids)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|row| AuthorRef {
            id: row.get("id"),
            username: row.get("username"),
            display_name: row.get("display_name"),
            avatar_url: row.get("avatar_url"),
        })
        .collect())
}

/// 更新资料。
///
/// # Errors
/// 数据库错误。
pub async fn update_profile(
    db: impl PgExecutor<'_>,
    id: Uuid,
    display_name: Option<&str>,
    avatar_url: Option<&str>,
    bio: Option<&str>,
    timezone: Option<&str>,
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE users
        SET display_name = COALESCE($2, display_name),
            avatar_url = CASE WHEN $3::text IS NULL THEN avatar_url ELSE NULLIF($3, '') END,
            bio = COALESCE($4, bio), timezone = COALESCE($5, timezone)
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .bind(display_name)
    .bind(avatar_url)
    .bind(bio)
    .bind(timezone)
    .execute(db)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 改状态。
///
/// # Errors
/// 数据库错误。
pub async fn set_user_status(
    db: impl PgExecutor<'_>,
    id: Uuid,
    status: &str,
) -> Result<(), RepoError> {
    sqlx::query("UPDATE users SET status = $2::user_status WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .bind(status)
        .execute(db)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 改组。
///
/// # Errors
/// 数据库错误。
pub async fn set_user_group(
    db: impl PgExecutor<'_>,
    id: Uuid,
    group_key: &str,
) -> Result<(), RepoError> {
    sqlx::query("UPDATE users SET group_key = $2 WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .bind(group_key)
        .execute(db)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 软删除用户。
///
/// # Errors
/// 数据库错误。
pub async fn soft_delete_user(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE users SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .execute(db)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}
