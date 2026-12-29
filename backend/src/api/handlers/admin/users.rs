use super::{LimitQuery, finish_page};
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::AppError;
use crate::perm::Permissions;
use crate::repo;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use uuid::Uuid;

fn user_json(user: &repo::users::UserRow, permissions: Option<Permissions>) -> Value {
    json!({
        "id": user.id,
        "username": user.username,
        "email": user.email,
        "display_name": user.display_name,
        "avatar_url": user.avatar_url,
        "bio": user.bio,
        "group": user.group_key,
        "is_admin": user.is_admin,
        "status": user.status,
        "ban": user.ban.as_ref().map(|ban| json!({
            "id": ban.id,
            "reason": ban.reason,
            "banned_at": ban.banned_at,
            "banned_until": ban.banned_until,
        })),
        "timezone": user.timezone,
        "permissions": permissions,
        "email_verified_at": user.email_verified_at,
        "last_login_at": user.last_login_at,
        "created_at": user.created_at,
    })
}

/// `GET /api/v1/users`
#[utoipa::path(
    get,
    path = "/api/v1/users",
    tag = "users",
    params(
        ("page_size" = Option<i64>, Query, description = "1–100, default and cap from site settings"),
        ("cursor" = Option<String>, Query, description = "Cursor from the previous page"),
        ("sort" = Option<String>, Query, description = "Supported order: created_at:desc")
    ),
    responses((status = 200, description = "Users", body = wire::Paged<wire::ManagedUser>))
)]
pub async fn list_users(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<LimitQuery>,
) -> Response {
    if let Err(error) = user.require_admin() {
        return error.into_response();
    }
    let (limit, after) = match query.page(&state).await {
        Ok(page) => page,
        Err(error) => return error.into_response(),
    };
    match repo::users::list(state.db(), limit + 1, after).await {
        Ok(mut rows) => {
            let meta = finish_page(&mut rows, limit, |row| {
                format!("{}:{}", row.created_at.to_jiff().as_microsecond(), row.id)
            });
            let items: Vec<_> = rows.iter().map(|row| user_json(row, None)).collect();
            json::ok_with_meta(items, meta).into_response()
        }
        Err(error) => handlers::internal(error).into_response(),
    }
}

/// `GET /api/v1/users/{id}`
#[utoipa::path(
    get,
    path = "/api/v1/users/{id}",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses((status = 200, description = "User", body = wire::ApiResponse<wire::ManagedUser>))
)]
pub async fn get_user(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if actor.user.id != id
        && let Err(error) = actor.require_admin()
    {
        return error.into_response();
    }
    let row = match repo::users::find_by_id(state.db(), id).await {
        Ok(Some(row)) => row,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(error) => return handlers::internal(error).into_response(),
    };
    let permissions = match repo::users::permissions(state.db(), id).await {
        Ok(permissions) => permissions,
        Err(error) => return handlers::internal(error).into_response(),
    };
    json::ok(user_json(&row, Some(permissions))).into_response()
}

pub(super) async fn updated_user(state: &AppState, id: Uuid) -> Response {
    match repo::users::find_by_id(state.db(), id).await {
        Ok(Some(row)) => match repo::users::permissions(state.db(), id).await {
            Ok(permissions) => json::ok(user_json(&row, Some(permissions))).into_response(),
            Err(error) => handlers::internal(error).into_response(),
        },
        Ok(None) => AppError::NotFound.into_response(),
        Err(error) => handlers::internal(error).into_response(),
    }
}
