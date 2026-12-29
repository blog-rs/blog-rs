use super::authorization;
use super::authorization::AccessChange;
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::AppError;
use crate::perm::Permissions;
use crate::repo;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

/// `DELETE /api/v1/users/{id}`
#[utoipa::path(
    delete,
    path = "/api/v1/users/{id}",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses((status = 200, description = "Deleted", body = wire::ApiResponse<wire::Deleted>))
)]
pub async fn delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = authorization::change_access(&state, &actor, id, AccessChange::Delete).await
    {
        return error.into_response();
    }
    json::ok(json!({ "deleted": true })).into_response()
}

/// Requested membership group for a user.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct GroupBody {
    group: String,
}

/// `PUT /api/v1/users/{id}/group`
#[utoipa::path(
    put,
    path = "/api/v1/users/{id}/group",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    request_body = GroupBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::GroupResult>))
)]
pub async fn set_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<GroupBody>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let Some(group) = Some(body.group.as_str()).filter(|group| {
        matches!(
            *group,
            "reader" | "member" | "author" | "admin" | "superadmin" | "root"
        )
    }) else {
        return authorization::field_error("group", "must be one of the built-in group labels")
            .into_response();
    };
    if let Err(error) = actor.require_admin() {
        return error.into_response();
    }
    let mut tx = match state.db().begin().await {
        Ok(tx) => tx,
        Err(error) => return AppError::Internal(anyhow::anyhow!(error)).into_response(),
    };
    // 软删除的用户与不存在等价：必须带 `deleted_at IS NULL`，并且按影响行数返回 404，
    // 否则对已删除账号的写入会"成功"并留下审计记录。
    let updated =
        match sqlx::query("UPDATE users SET group_key = $2 WHERE id = $1 AND deleted_at IS NULL")
            .bind(id)
            .bind(group)
            .execute(&mut *tx)
            .await
        {
            Ok(result) => result.rows_affected(),
            Err(error) => return AppError::Internal(anyhow::anyhow!(error)).into_response(),
        };
    if updated == 0 {
        return AppError::NotFound.into_response();
    }
    if let Err(error) = repo::audit::append(
        &mut tx,
        actor
            .audit("user.group.updated", "user")
            .target(id.to_string())
            .after(json!({ "group": group })),
    )
    .await
    {
        return handlers::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    json::ok(json!({ "id": id, "group": group })).into_response()
}

/// Replacement set of content permissions for a user.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PermissionsBody {
    #[schema(value_type=crate::api::dto::auth::PermissionMatrix)]
    permissions: Permissions,
}

/// `PUT /api/v1/users/{id}/permissions`
#[utoipa::path(
    put,
    path = "/api/v1/users/{id}/permissions",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    request_body = PermissionsBody,
    responses((status = 200, description = "Replaced", body = wire::ApiResponse<wire::PermissionsResult>))
)]
pub async fn set_permissions(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<PermissionsBody>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = authorization::change_access(
        &state,
        &actor,
        id,
        AccessChange::Permissions(body.permissions),
    )
    .await
    {
        return error.into_response();
    }
    json::ok(json!({ "id": id, "permissions": body.permissions })).into_response()
}

/// Requested administrator status for a user.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct AdminBody {
    is_admin: bool,
}

/// `PUT /api/v1/users/{id}/admin`
#[utoipa::path(
    put,
    path = "/api/v1/users/{id}/admin",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    request_body = AdminBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::AdminResult>))
)]
pub async fn set_admin(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<AdminBody>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) =
        authorization::change_access(&state, &actor, id, AccessChange::Admin(body.is_admin)).await
    {
        return error.into_response();
    }
    json::ok(json!({ "id": id, "is_admin": body.is_admin })).into_response()
}
