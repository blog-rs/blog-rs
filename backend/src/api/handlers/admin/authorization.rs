//! 管理员账号变更：内容权限 JSON、内置管理员开关、状态与软删除。
//!
//! 所有变更在同一个事务里完成，并用 advisory lock 串行化；
//! 最后一名活跃管理员不可被降级、封禁或删除。

use crate::api::handlers;
use crate::api::middleware::auth::CurrentUser;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::perm::Permissions;
use crate::repo;
use crate::repo::users;

/// 构造 422 字段错误。
pub fn field_error(field: &str, message: &str) -> AppError {
    AppError::Validation(vec![FieldError {
        field: field.to_owned(),
        message: message.to_owned(),
    }])
}

/// 一次账号变更。
pub enum AccessChange {
    /// 替换内容权限。
    Permissions(Permissions),
    /// 设置/撤销内置管理员。
    Admin(bool),
    /// 封禁：`until = None` 表示永久；`reason` 可选。
    Ban {
        /// 封禁原因。
        reason: Option<String>,
        /// 解封时间。
        until: Option<DateTime<Utc>>,
    },
    /// 解除封禁。
    Unban,
    /// 软删除。
    Delete,
}

/// 应用一次账号变更，并写审计。
///
/// # Errors
/// 非管理员、目标不存在、触碰最后一名管理员，或数据库错误。
pub async fn change_access(
    state: &AppState,
    current: &CurrentUser,
    target_id: Uuid,
    change: AccessChange,
) -> Result<(), AppError> {
    let actor_id = current.user.id;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    users::lock_access_changes(&mut tx)
        .await
        .map_err(handlers::internal)?;

    let actor = users::find_by_id(&mut *tx, actor_id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    if !actor.is_admin {
        return Err(AppError::NotFound);
    }
    let target = users::find_by_id(&mut *tx, target_id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;

    check_admin_change(&mut tx, actor_id, &target, &change).await?;

    let audit = match &change {
        AccessChange::Permissions(permissions) => {
            users::set_permissions(&mut tx, target_id, *permissions, actor_id)
                .await
                .map_err(handlers::internal)?;
            current
                .audit("permission.update", "user")
                .target(target_id.to_string())
                .after(serde_json::json!({ "permissions": permissions }))
        }
        AccessChange::Admin(enabled) => {
            users::set_admin(&mut tx, target_id, *enabled)
                .await
                .map_err(handlers::internal)?;
            current
                .audit(
                    if *enabled {
                        "user.admin.granted"
                    } else {
                        "user.admin.revoked"
                    },
                    "user",
                )
                .target(target_id.to_string())
        }
        AccessChange::Ban { reason, until } => {
            users::set_ban(&mut tx, target_id, reason.as_deref(), *until, actor_id)
                .await
                .map_err(handlers::internal)?;
            current
                .audit("user.banned", "user")
                .target(target_id.to_string())
                .after(serde_json::json!({ "reason": reason, "until": until }))
        }
        AccessChange::Unban => {
            users::unban(&mut tx, target_id, actor_id)
                .await
                .map_err(handlers::internal)?;
            current
                .audit("user.unbanned", "user")
                .target(target_id.to_string())
        }
        AccessChange::Delete => {
            users::soft_delete(&mut tx, target_id)
                .await
                .map_err(handlers::internal)?;
            current
                .audit("user.deleted", "user")
                .target(target_id.to_string())
        }
    };
    repo::audit::append(&mut tx, audit)
        .await
        .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(())
}

async fn check_admin_change(
    conn: &mut sqlx::PgConnection,
    actor_id: Uuid,
    target: &users::UserRow,
    change: &AccessChange,
) -> Result<(), AppError> {
    let target_id = target.id;
    let removes_admin = target.is_admin
        && match change {
            AccessChange::Admin(false) | AccessChange::Delete => true,
            AccessChange::Ban { .. } => target.status == "active",
            _ => false,
        };
    if removes_admin {
        if target_id == actor_id {
            return Err(AppError::forbidden(
                "you cannot demote, ban or delete yourself",
            ));
        }
        if users::count_active_admins(conn)
            .await
            .map_err(handlers::internal)?
            <= 1
        {
            return Err(AppError::forbidden(
                "the last active administrator cannot be removed",
            ));
        }
    }
    if matches!(change, AccessChange::Delete | AccessChange::Ban { .. }) && target_id == actor_id {
        return Err(AppError::forbidden(
            "you cannot ban or delete your own account",
        ));
    }

    Ok(())
}
