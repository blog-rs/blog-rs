use super::{invalid_code, recovery_codes, totp_code_matches};
use crate::api::dto::responses as wire;
use crate::api::handlers::setup::map_auth_error;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::{AppError, AppResult};
use crate::repo::factors;
use crate::{auth, repo};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[doc = concat!(
    "Credentials required to disable TOTP. See [`",
    stringify!(disable_totp),
    "`]."
)]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct DisableBody {
    /// Current password.
    pub password: String,
    /// Current TOTP or recovery code.
    pub code: String,
}

/// `DELETE /api/v1/auth/2fa/totp`
#[utoipa::path(
    delete,
    path = "/api/v1/auth/2fa/totp",
    tag = "auth",
    summary = "Disable two-factor authentication",
    description = "Requires the current password and a current TOTP or recovery code. Accounts whose admin flag is subject to the configured two-factor policy cannot disable it.",
    request_body = DisableBody,
    responses((status = 200, description = "Disabled", body = wire::ApiResponse<wire::FactorResult>))
)]
pub async fn disable_totp(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<DisableBody>,
) -> Response {
    try_disable_totp(state, headers, user, body)
        .await
        .into_response()
}

async fn try_disable_totp(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    body: DisableBody,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    if auth::two_factor_required(&state.config().auth.two_factor_policy, user.user.is_admin) {
        return Err(AppError::forbidden(
            "two-factor authentication is required by policy and cannot be disabled",
        ));
    }
    check_password(&state, &user, &body.password).await?;
    let factor = match factors::load(state.db(), user.user.id).await {
        Ok(Some(factor)) => factor,
        Ok(None) => return Ok(json::ok(json!({ "enabled": false })).into_response()),
        Err(error) => return Err(handlers::internal(error)),
    };
    let secret_ok = totp_code_matches(&state, user.user.id, &factor, &body.code).await?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    if !secret_ok {
        consume_recovery(&mut tx, user.user.id, &body.code).await?;
    }
    factors::disable(&mut tx, user.user.id)
        .await
        .map_err(handlers::internal)?;
    repo::audit::append(
        &mut tx,
        user.audit("auth.2fa_disabled", "user")
            .target(user.user.id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(json::ok(json!({ "enabled": false })).into_response())
}

#[doc = concat!(
    "Credentials required to replace all recovery codes. See [`",
    stringify!(regenerate_codes),
    "`]."
)]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PasswordRegen {
    /// Current password.
    pub password: String,
    /// Current TOTP or recovery code.
    pub code: String,
}

/// `POST /api/v1/auth/2fa/recovery-codes`
#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/recovery-codes",
    tag = "auth",
    summary = "Regenerate recovery codes",
    description = "Requires the current password and a current TOTP or recovery code. All previous recovery codes are invalidated.",
    request_body = PasswordRegen,
    responses((status = 200, description = "Regenerated", body = wire::ApiResponse<wire::RecoveryCodes>))
)]
pub async fn regenerate_codes(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<PasswordRegen>,
) -> Response {
    try_regenerate_codes(state, headers, user, body)
        .await
        .into_response()
}

async fn try_regenerate_codes(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    body: PasswordRegen,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    check_password(&state, &user, &body.password).await?;
    let factor = match factors::load(state.db(), user.user.id).await {
        Ok(Some(factor)) if factor.totp_confirmed_at.is_some() => factor,
        Ok(_) => {
            return Err(AppError::BadRequest(
                "two-factor authentication is not enabled".to_owned(),
            ));
        }
        Err(error) => return Err(handlers::internal(error)),
    };
    let secret_ok = totp_code_matches(&state, user.user.id, &factor, &body.code).await?;
    let (codes, hashes) = recovery_codes();
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    if !secret_ok {
        consume_recovery(&mut tx, user.user.id, &body.code).await?;
    }
    factors::replace_codes(&mut tx, user.user.id, &hashes)
        .await
        .map_err(handlers::internal)?;
    repo::audit::append(
        &mut tx,
        user.audit("auth.2fa_recovery_codes_regenerated", "user")
            .target(user.user.id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(json::ok(json!({ "enabled": true, "recovery_codes": codes })).into_response())
}

async fn check_password(state: &AppState, user: &CurrentUser, password: &str) -> AppResult<()> {
    if !state
        .auth()
        .verify_password(password, &user.user.password_hash)
        .await
        .map_err(map_auth_error)?
    {
        return Err(AppError::Unauthorized(
            "Invalid username or password".to_owned(),
        ));
    }
    Ok(())
}

async fn consume_recovery(
    conn: &mut sqlx::PgConnection,
    user_id: Uuid,
    code: &str,
) -> AppResult<()> {
    if !factors::consume_recovery(conn, user_id, code)
        .await
        .map_err(handlers::internal)?
    {
        return Err(invalid_code());
    }
    Ok(())
}
