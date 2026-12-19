//! 用户仓储。

mod access;
mod bans;
mod lookup;
mod sessions;

pub(crate) use access::lock_access_changes;
pub use access::{count_active_admins, make_admin, permissions, set_admin, set_permissions};
pub use bans::{clear_expired_ban, set_ban, unban};
pub use lookup::{find_by_id, find_by_username};
pub(crate) use lookup::{find_with_permissions, list};
pub use sessions::{
    bump_session_version, revoke_session_version, touch_last_login, update_password,
};

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::{RepoError, map_sqlx};
use crate::perm::Permissions;

/// 一条生效中的封禁记录。
#[derive(Debug, Clone)]
pub struct Ban {
    /// 记录 id。
    pub id: Uuid,
    /// 封禁原因。
    pub reason: Option<String>,
    /// 封禁开始时间。
    pub banned_at: DateTime<Utc>,
    /// 解封时间；`None` 表示永久封禁。
    pub banned_until: Option<DateTime<Utc>>,
}

/// 用户的持久化形态。
///
/// 注意：`password_hash` 在这个结构体里，**绝不能**被序列化进任何 API 响应。
/// API 层用独立的 DTO，不直接暴露本结构体。
#[derive(Debug, Clone)]
pub struct UserRow {
    /// 主键。
    pub id: Uuid,
    /// 用户名（citext，大小写不敏感）。
    pub username: String,
    /// 邮箱（citext）。
    pub email: String,
    /// 密码哈希串（自带算法前缀）。
    pub password_hash: String,
    /// 展示名。
    pub display_name: String,
    /// 头像 URL。
    pub avatar_url: Option<String>,
    /// 个人简介。
    pub bio: String,
    /// 所属用户组 key（纯标签，不参与权限判定）。
    pub group_key: String,
    /// 是否内置管理员。
    pub is_admin: bool,
    /// 会话版本。改密、登出全部或封禁时递增，用来立即作废旧 access token。
    pub session_version: i64,
    /// 状态：`active` / `banned`（与 `user_bans` 的生效记录同步）。
    pub status: String,
    /// 当前生效的封禁记录（无则为 `None`）。
    pub ban: Option<Ban>,
    /// IANA 时区名。
    pub timezone: String,
    /// 邮箱验证时间。
    pub email_verified_at: Option<DateTime<Utc>>,
    /// 最近登录时间。
    pub last_login_at: Option<DateTime<Utc>>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
}

fn row_to_user(row: &sqlx::postgres::PgRow) -> UserRow {
    UserRow {
        id: row.get("id"),
        username: row.get("username"),
        email: row.get("email"),
        password_hash: row.get("password_hash"),
        display_name: row.get("display_name"),
        avatar_url: row.get("avatar_url"),
        bio: row.get("bio"),
        group_key: row.get("group_key"),
        is_admin: row.get("is_admin"),
        session_version: row.get("session_version"),
        status: row.get("status"),
        ban: row.get::<Option<Uuid>, _>("ban_id").map(|id| Ban {
            id,
            reason: row.get("ban_reason"),
            banned_at: row.get("ban_banned_at"),
            banned_until: row.get("ban_until"),
        }),
        timezone: row.get("timezone"),
        email_verified_at: row.get("email_verified_at"),
        last_login_at: row.get("last_login_at"),
        created_at: row.get("created_at"),
    }
}

/// 在给定连接（通常是事务）里插入用户，返回其 id。
///
/// 参数化绑定；唯一约束由数据库保证，冲突会映射成 [`RepoError::Conflict`]。
///
/// # Errors
/// 数据库错误或唯一约束冲突。
pub async fn insert_user(
    conn: &mut PgConnection,
    username: &str,
    email: &str,
    password_hash: &str,
    display_name: &str,
    group_key: &str,
) -> Result<Uuid, RepoError> {
    let id: Uuid = sqlx::query_scalar(
        r"
        INSERT INTO users (username, email, password_hash, display_name, group_key)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        ",
    )
    .bind(username)
    .bind(email)
    .bind(password_hash)
    .bind(display_name)
    .bind(group_key)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;

    sqlx::query("INSERT INTO user_permissions (user_id, permissions) VALUES ($1, $2)")
        .bind(id)
        .bind(sqlx::types::Json(Permissions::read_only()))
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;

    Ok(id)
}

/// 软删除用户。
///
/// # Errors
/// 数据库错误。
pub async fn soft_delete(conn: &mut PgConnection, user_id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE users SET deleted_at = now()
         WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(user_id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}
