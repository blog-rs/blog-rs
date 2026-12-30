use super::comment_status_out;
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::{AppError, FieldError};
use crate::perm::{Action, Resource};
use crate::repo;
use crate::repo::catalog;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

async fn moderate(
    state: &AppState,
    headers: &HeaderMap,
    user: &CurrentUser,
    id: Uuid,
    status: &str,
) -> Result<Response, AppError> {
    user.require_csrf(state, headers).await?;
    user.require_admin()?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    if !catalog::set_comment_status(&mut tx, id, status)
        .await
        .map_err(handlers::internal)?
    {
        return Err(AppError::NotFound);
    }

    let action = if status == "visible" {
        "comment.approved"
    } else {
        "comment.rejected"
    };
    repo::audit::append(
        &mut tx,
        user.audit(action, "comment")
            .target(id.to_string())
            .after(json!({ "status": status })),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(json::ok(json!({ "id": id, "status": comment_status_out(status) })).into_response())
}

#[doc = concat!(
    "Requested moderation status for a comment. See [`",
    stringify!(update_comment),
    "`]."
)]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CommentModerationBody {
    /// Target moderation state: `visible` (approved) or `rejected`.
    pub status: String,
}

/// `PATCH /api/v1/comments/{id}`
#[utoipa::path(
    patch,
    path = "/api/v1/comments/{id}",
    tag = "comments",
    summary = "Moderate a comment",
    params(("id" = Uuid, Path, description = "Comment id")),
    request_body = CommentModerationBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::CommentTransition>), (status = 422, description = "Validation failed"))
)]
pub async fn update_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<CommentModerationBody>,
) -> Response {
    let target = match body.status.as_str() {
        "visible" | "approved" => "visible",
        "rejected" | "hidden" => "hidden",
        _ => {
            return AppError::Validation(vec![FieldError {
                field: "status".to_owned(),
                message: "must be `visible` or `rejected`".to_owned(),
            }])
            .into_response();
        }
    };
    moderate(&state, &headers, &user, id, target)
        .await
        .into_response()
}

/// `DELETE /api/v1/comments/{id}`
#[utoipa::path(
    delete,
    path = "/api/v1/comments/{id}",
    tag = "comments",
    params(("id" = Uuid, Path, description = "Comment id")),
    responses((status = 200, description = "Deleted", body = wire::ApiResponse<wire::Deleted>))
)]
pub async fn delete_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    try_delete_comment(state, headers, user, id)
        .await
        .into_response()
}

async fn try_delete_comment(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    id: Uuid,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    let existing = catalog::find_comment(state.db(), id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    user.require(Resource::Comment, Action::Delete, existing.user_id)?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    catalog::delete_comment(&mut tx, id)
        .await
        .map_err(handlers::internal)?;
    repo::audit::append(
        &mut tx,
        user.audit("comment.deleted", "comment")
            .target(id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(json::ok(json!({ "deleted": true })).into_response())
}
