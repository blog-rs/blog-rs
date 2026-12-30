use super::authorization::AccessChange;
use super::{authorization, updated_user};
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use jiff_sqlx::Timestamp;
use serde::Deserialize;
use uuid::Uuid;

/// Optional reason and expiry for an account ban.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct BanBody {
    reason: Option<String>,
    until: Option<Timestamp>,
}

/// `PUT /api/v1/users/{id}/ban`
#[utoipa::path(
    put,
    path = "/api/v1/users/{id}/ban",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    request_body = BanBody,
    responses((status = 200, description = "Banned", body = wire::ApiResponse<wire::ManagedUser>))
)]
pub async fn set_ban(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<BanBody>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let reason = body
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if reason
        .as_ref()
        .is_some_and(|value| value.chars().count() > 500)
    {
        return authorization::field_error("reason", "must contain at most 500 characters")
            .into_response();
    }
    if body
        .until
        .is_some_and(|until| until.to_jiff() <= jiff::Timestamp::now())
    {
        return authorization::field_error("until", "must be in the future").into_response();
    }
    if let Err(error) = authorization::change_access(
        &state,
        &actor,
        id,
        AccessChange::Ban {
            reason,
            until: body.until,
        },
    )
    .await
    {
        return error.into_response();
    }
    updated_user(&state, id).await
}

/// `DELETE /api/v1/users/{id}/ban`
#[utoipa::path(
    delete,
    path = "/api/v1/users/{id}/ban",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses((status = 200, description = "Unbanned", body = wire::ApiResponse<wire::ManagedUser>))
)]
pub async fn unban_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = authorization::change_access(&state, &actor, id, AccessChange::Unban).await
    {
        return error.into_response();
    }
    updated_user(&state, id).await
}
