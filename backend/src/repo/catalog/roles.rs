use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 新建角色并写入差量。
///
/// # Errors
/// 数据库错误或键冲突。
pub async fn insert_role(
    conn: &mut PgConnection,
    key: &str,
    name: &str,
    description: &str,
    created_by: Uuid,
    permissions: &[(String, String)],
) -> Result<(Uuid, DateTime<Utc>), RepoError> {
    let (id, created_at) = sqlx::query_as(
        r"
        INSERT INTO roles (key, name, description, created_by)
        VALUES ($1, $2, $3, $4)
        RETURNING id, created_at
        ",
    )
    .bind(key)
    .bind(name)
    .bind(description)
    .bind(created_by)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    for (permission, effect) in permissions {
        sqlx::query(
            r"
            INSERT INTO role_permissions (role_id, permission, effect)
            VALUES ($1, $2, $3::perm_effect)
            ",
        )
        .bind(id)
        .bind(permission)
        .bind(effect)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    }
    Ok((id, created_at))
}

/// 用户的角色授予。
#[derive(Debug, Clone)]
pub struct RoleGrant {
    /// 角色 id。
    pub role_id: Uuid,
    /// 过期时间。
    pub expires_at: Option<DateTime<Utc>>,
}

/// 某用户的角色。
///
/// # Errors
/// 数据库错误。
pub async fn user_roles(pool: &PgPool, user_id: Uuid) -> Result<Vec<RoleGrant>, RepoError> {
    let rows = sqlx::query(
        "SELECT role_id, expires_at FROM user_roles WHERE user_id = $1 ORDER BY granted_at",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|row| RoleGrant {
            role_id: row.get("role_id"),
            expires_at: row.get("expires_at"),
        })
        .collect())
}

/// 替换用户角色集合。
///
/// # Errors
/// 数据库错误。
pub async fn replace_user_roles(
    conn: &mut PgConnection,
    user_id: Uuid,
    granted_by: Uuid,
    grants: &[RoleGrant],
) -> Result<(), RepoError> {
    sqlx::query("DELETE FROM user_roles WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    for grant in grants {
        sqlx::query(
            r"
            INSERT INTO user_roles (user_id, role_id, granted_by, expires_at)
            VALUES ($1, $2, $3, $4)
            ",
        )
        .bind(user_id)
        .bind(grant.role_id)
        .bind(granted_by)
        .bind(grant.expires_at)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    }
    Ok(())
}
