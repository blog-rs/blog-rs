use chrono::{DateTime, Utc};
use sqlx::{PgExecutor, PgPool, Row};
use uuid::Uuid;

use super::{UserRow, row_to_user};
use crate::perm::{Permissions, Principal};
use crate::repo::{RepoError, map_sqlx};

/// 按用户名查找（大小写不敏感，软删除的不算）。
///
/// # Errors
/// 数据库错误。
pub async fn find_by_username(pool: &PgPool, username: &str) -> Result<Option<UserRow>, RepoError> {
    // ⚠️ SQL 必须是**字面量**：sqlx 0.9 的 `SqlSafeStr` 会让运行时拼接的
    // 字符串直接编译失败（`dynamic SQL strings should be audited for possible injections`）。
    // 规格书 §7.1「禁止任何形式的字符串拼接 SQL」在这里变成了编译期约束，而不是纪律要求。
    let row = sqlx::query(
        r"
        SELECT
            u.id,
            u.username::text       AS username,
            u.email::text          AS email,
            u.password_hash,
            u.display_name,
            u.avatar_url,
            u.bio,
            u.group_key,
            u.is_admin,
            u.session_version,
            u.status::text         AS status,
            b.id                   AS ban_id,
            b.reason               AS ban_reason,
            b.banned_at            AS ban_banned_at,
            b.banned_until         AS ban_until,
            u.timezone,
            u.email_verified_at,
            u.last_login_at,
            u.created_at
        FROM users u
        LEFT JOIN user_bans b
               ON b.user_id = u.id
              AND b.lifted_at IS NULL
              AND (b.banned_until IS NULL OR b.banned_until > now())
        WHERE u.username = $1 AND u.deleted_at IS NULL
        ",
    )
    .bind(username)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(row_to_user))
}

/// 按 id 查找。
///
/// # Errors
/// 数据库错误。
pub async fn find_by_id(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<UserRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT
            u.id,
            u.username::text       AS username,
            u.email::text          AS email,
            u.password_hash,
            u.display_name,
            u.avatar_url,
            u.bio,
            u.group_key,
            u.is_admin,
            u.session_version,
            u.status::text         AS status,
            b.id                   AS ban_id,
            b.reason               AS ban_reason,
            b.banned_at            AS ban_banned_at,
            b.banned_until         AS ban_until,
            u.timezone,
            u.email_verified_at,
            u.last_login_at,
            u.created_at
        FROM users u
        LEFT JOIN user_bans b
               ON b.user_id = u.id
              AND b.lifted_at IS NULL
              AND (b.banned_until IS NULL OR b.banned_until > now())
        WHERE u.id = $1 AND u.deleted_at IS NULL
        ",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(row_to_user))
}

/// Load the admin user list with stable keyset pagination.
pub(crate) async fn list(
    db: &PgPool,
    limit: i64,
    after: Option<(DateTime<Utc>, Uuid)>,
) -> Result<Vec<UserRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT u.id, u.username::text AS username, u.email::text AS email, '' AS password_hash,
               u.display_name, u.avatar_url, u.bio, u.group_key, u.is_admin, u.session_version,
               u.status::text AS status,
               b.id AS ban_id, b.reason AS ban_reason,
               b.banned_at AS ban_banned_at, b.banned_until AS ban_until,
               u.timezone, u.email_verified_at, u.last_login_at, u.created_at
        FROM users u
        LEFT JOIN user_bans b
               ON b.user_id = u.id
              AND b.lifted_at IS NULL
              AND (b.banned_until IS NULL OR b.banned_until > now())
        WHERE u.deleted_at IS NULL
          AND ($2::timestamptz IS NULL OR (u.created_at, u.id) < ($2, $3))
        ORDER BY u.created_at DESC, u.id DESC
        LIMIT $1
        ",
    )
    .bind(limit)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id))
    .fetch_all(db)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(row_to_user).collect())
}

/// Load the authenticated account and its JSON permission matrix from the same
/// statement snapshot. Permission changes are visible on the next request.
pub(crate) async fn find_with_permissions(
    db: &PgPool,
    id: Uuid,
) -> Result<Option<(UserRow, Principal)>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT u.id, u.username::text AS username, u.email::text AS email, u.password_hash,
               u.display_name, u.avatar_url, u.bio, u.group_key, u.is_admin, u.session_version,
               u.status::text AS status,
               b.id AS ban_id, b.reason AS ban_reason,
               b.banned_at AS ban_banned_at, b.banned_until AS ban_until,
               u.timezone, u.email_verified_at, u.last_login_at, u.created_at,
               up.permissions AS permissions
        FROM users u
        LEFT JOIN user_permissions up ON up.user_id = u.id
        LEFT JOIN user_bans b
               ON b.user_id = u.id
              AND b.lifted_at IS NULL
              AND (b.banned_until IS NULL OR b.banned_until > now())
        WHERE u.id = $1 AND u.deleted_at IS NULL
        ",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(map_sqlx)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let user = row_to_user(&row);
    let permissions = row
        .try_get::<Option<sqlx::types::Json<Permissions>>, _>("permissions")?
        .map_or_else(Permissions::read_only, |json| json.0);
    let principal = Principal::new(user.id, user.is_admin, permissions);
    Ok(Some((user, principal)))
}
