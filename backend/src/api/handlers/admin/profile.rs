use super::{authorization, updated_user};
use crate::api::dto::responses as wire;
use crate::api::handlers;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::error::AppError;
use crate::repo::catalog;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use uuid::Uuid;

/// Editable account profile fields.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ProfileBody {
    display_name: Option<String>,
    avatar_url: Option<String>,
    bio: Option<String>,
    timezone: Option<String>,
    status: Option<String>,
}

/// `PATCH /api/v1/users/me`
#[utoipa::path(
    patch,
    path = "/api/v1/users/me",
    tag = "users",
    request_body = ProfileBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::ManagedUser>))
)]
pub async fn patch_me(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<ProfileBody>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    apply_profile(&state, user.user.id, &body).await
}

/// `PATCH /api/v1/users/{id}`
#[utoipa::path(
    patch,
    path = "/api/v1/users/{id}",
    tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    request_body = ProfileBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::ManagedUser>))
)]
pub async fn patch_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ProfileBody>,
) -> Response {
    if let Err(error) = actor.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if body.status.is_some() {
        return authorization::field_error("status", "use PUT /api/v1/users/{id}/ban instead")
            .into_response();
    }
    if id != actor.user.id
        && let Err(error) = actor.require_admin()
    {
        return error.into_response();
    }
    apply_profile(&state, id, &body).await
}

async fn apply_profile(state: &AppState, id: Uuid, body: &ProfileBody) -> Response {
    if let Err(error) = update_profile(state.db(), id, body).await {
        return error.into_response();
    }
    updated_user(state, id).await
}

async fn update_profile(
    db: impl sqlx::PgExecutor<'_>,
    id: Uuid,
    body: &ProfileBody,
) -> Result<(), AppError> {
    if body
        .display_name
        .as_ref()
        .is_some_and(|name| !(1..=64).contains(&name.chars().count()))
    {
        return Err(authorization::field_error(
            "display_name",
            "must contain between 1 and 64 characters",
        ));
    }
    if body
        .bio
        .as_ref()
        .is_some_and(|bio| bio.chars().count() > 2000)
    {
        return Err(authorization::field_error(
            "bio",
            "must contain at most 2000 characters",
        ));
    }
    let timezone = body.timezone.as_deref().filter(|zone| !zone.is_empty());
    if timezone.is_some_and(|zone| !crate::api::timezone::validate(zone)) {
        return Err(authorization::field_error(
            "timezone",
            "must be a valid IANA time zone",
        ));
    }
    let avatar = body.avatar_url.as_deref();
    if avatar.is_some_and(|url| {
        !url.is_empty() && !url.starts_with("https://") && !url.starts_with("http://")
    }) {
        return Err(authorization::field_error(
            "avatar_url",
            "must be an http(s) URL",
        ));
    }
    catalog::update_profile(
        db,
        id,
        body.display_name.as_deref(),
        avatar,
        body.bio.as_deref(),
        timezone,
    )
    .await
    .map_err(handlers::internal)
}
