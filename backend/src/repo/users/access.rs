use sqlx::{PgConnection, PgExecutor};
use uuid::Uuid;

use crate::perm::Permissions;
use crate::repo::{RepoError, map_sqlx};

/// 把用户设为内置管理员并授予全部内容权限（用于引导创建 root）。
///
/// # Errors
/// 数据库错误。
pub async fn make_admin(conn: &mut PgConnection, user_id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE users SET is_admin = true WHERE id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    sqlx::query(
        "UPDATE user_permissions
         SET permissions = $2, updated_by = $1, updated_at = now()
         WHERE user_id = $1",
    )
    .bind(user_id)
    .bind(sqlx::types::Json(Permissions::full()))
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 读取用户的内容权限；没有行时按只读处理。
///
/// # Errors
/// 数据库错误。
pub async fn permissions(db: impl PgExecutor<'_>, user_id: Uuid) -> Result<Permissions, RepoError> {
    let stored = sqlx::query_scalar::<_, sqlx::types::Json<Permissions>>(
        "SELECT permissions FROM user_permissions WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(db)
    .await
    .map_err(map_sqlx)?;
    Ok(stored.map_or_else(Permissions::read_only, |json| json.0))
}

/// 替换用户的内容权限（不存在时插入）。
///
/// # Errors
/// 数据库错误。
pub async fn set_permissions(
    conn: &mut PgConnection,
    user_id: Uuid,
    permissions: Permissions,
    actor_id: Uuid,
) -> Result<(), RepoError> {
    sqlx::query(
        "INSERT INTO user_permissions (user_id, permissions, updated_by)
         VALUES ($1, $2, $3)
         ON CONFLICT (user_id) DO UPDATE
         SET permissions = EXCLUDED.permissions,
             updated_by = EXCLUDED.updated_by,
             updated_at = now()",
    )
    .bind(user_id)
    .bind(sqlx::types::Json(permissions))
    .bind(actor_id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 设置内置管理员开关。
///
/// # Errors
/// 数据库错误。
pub async fn set_admin(
    conn: &mut PgConnection,
    user_id: Uuid,
    enabled: bool,
) -> Result<(), RepoError> {
    sqlx::query("UPDATE users SET is_admin = $2 WHERE id = $1")
        .bind(user_id)
        .bind(enabled)
        .execute(conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// Serialize administrative access changes across API instances.
pub(crate) async fn lock_access_changes(db: &mut PgConnection) -> Result<(), RepoError> {
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *db)
        .await
        .map_err(map_sqlx)?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(7_649_210_494_485_339_i64)
        .execute(db)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 统计活跃管理员数量。用于「不得降级/禁用/删除最后一个管理员」。
///
/// # Errors
/// 数据库错误。
pub async fn count_active_admins(db: impl PgExecutor<'_>) -> Result<i64, RepoError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM users WHERE is_admin AND status = 'active' AND deleted_at IS NULL",
    )
    .fetch_one(db)
    .await
    .map_err(map_sqlx)?;
    Ok(count)
}
