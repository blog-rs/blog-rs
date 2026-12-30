use crate::api::dto::responses as wire;
use crate::api::handlers::auth::attach_session_cookies;
use crate::api::handlers::setup::map_auth_error;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::{AppError, FieldError};
use crate::repo;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

#[doc = concat!(
    "Current password and its replacement. See [`",
    stringify!(change_password),
    "`]."
)]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PasswordBody {
    current_password: String,
    new_password: String,
}

/// `PUT /api/v1/users/me/password`
#[utoipa::path(
    put,
    path = "/api/v1/users/me/password",
    tag = "users",
    summary = "Change the current user's password",
    description = "Requires the current password. Bumps the user's session version, revokes every other session, and sets a fresh session cookie for this browser.",
    request_body = PasswordBody,
    responses((status = 200, description = "Changed", body = wire::ApiResponse<wire::PasswordChanged>))
)]
pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<PasswordBody>,
) -> Response {
    try_change_password(state, headers, user, body)
        .await
        .into_response()
}

async fn try_change_password(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    body: PasswordBody,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    if body.new_password.chars().count() < 12 {
        return Err(AppError::Validation(vec![FieldError {
            field: "new_password".to_owned(),
            message: "must be at least 12 characters".to_owned(),
        }]));
    }
    let verified = state
        .auth()
        .verify_password(&body.current_password, &user.user.password_hash)
        .await
        .map_err(handlers::internal)?;
    if !verified {
        return Err(AppError::Unauthorized(
            "current password is wrong".to_owned(),
        ));
    }
    let hash = state
        .auth()
        .hash_password(&body.new_password)
        .await
        .map_err(map_auth_error)?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    repo::users::update_password(&mut tx, user.user.id, &hash)
        .await
        .map_err(handlers::internal)?;
    repo::audit::append(
        &mut tx,
        user.audit("auth.password_changed", "user")
            .target(user.user.id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    // The update above bumped users.session_version. Old access/refresh tokens
    // are already rejected by the version check; revoke the refresh keys as
    // cleanup, then issue a fresh cookie set for this browser so the caller is
    // not logged out by its own password change.
    if let Err(error) = state
        .auth()
        .revoke_all_refresh(&user.user.id.to_string())
        .await
    {
        tracing::error!(user_id = %user.user.id, error = %error, "could not revoke old refresh tokens");
    }
    let success = state
        .auth()
        .renew_session(user.user.id)
        .await
        .map_err(map_auth_error)?;
    let mut response = json::ok(json!({ "changed": true })).into_response();
    response = attach_session_cookies(
        response,
        &state,
        &success.access_token,
        &success.refresh_token,
        &success.csrf_token,
        success.expires_in,
        state.config().auth.refresh_ttl_secs,
    );
    Ok(response)
}
