use super::{recovery_codes, seal_key};
use crate::api::dto::responses as wire;
use crate::api::json;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::auth::totp;
use crate::error::AppError;
use crate::kv::KvStore;
use crate::repo::factors;
use crate::{auth, repo};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

/// `POST /api/v1/auth/2fa/totp`
#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/totp",
    tag = "auth",
    responses((status = 200, description = "Pending TOTP secret", body = wire::ApiResponse<wire::TotpEnrollment>))
)]
pub async fn setup_totp(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let secret = totp::random_secret();
    let sealed = totp::seal(&seal_key(&state), &secret);
    if let Err(error) = state
        .kv()
        .set_ex(
            &format!("auth:totp-pending:{}", user.user.id),
            &sealed,
            Duration::from_secs(600),
        )
        .await
    {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    let issuer = "Blog";
    json::ok(json!({
        "secret": auth::codec::to_base32(&secret),
        "otpauth_uri": totp::otpauth_uri(issuer, &user.user.username, &secret),
        "issuer": issuer,
        "account": user.user.username,
    }))
    .into_response()
}

/// One-time code that confirms enrollment of a pending TOTP secret.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CodeBody {
    /// One-time code.
    pub code: String,
}

/// `PUT /api/v1/auth/2fa/totp`
#[utoipa::path(
    put,
    path = "/api/v1/auth/2fa/totp",
    tag = "auth",
    request_body = CodeBody,
    responses((status = 200, description = "Enabled", body = wire::ApiResponse<wire::RecoveryCodes>))
)]
pub async fn enable_totp(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<CodeBody>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let Some(sealed) = state
        .kv()
        .get(&format!("auth:totp-pending:{}", user.user.id))
        .await
        .ok()
        .flatten()
    else {
        return AppError::BadRequest("Start setup again; the pending secret expired".to_owned())
            .into_response();
    };
    let Some(secret) = totp::open(&seal_key(&state), &sealed) else {
        return AppError::BadRequest("Pending secret could not be read".to_owned()).into_response();
    };
    if !totp::accept(
        &secret,
        &body.code,
        jiff::Timestamp::now().as_second().max(0) as u64,
    ) {
        return AppError::Unauthorized("Invalid authentication code".to_owned()).into_response();
    }
    let (codes, hashes) = recovery_codes();
    let mut tx = match state.db().begin().await {
        Ok(tx) => tx,
        Err(error) => return AppError::Internal(anyhow::anyhow!(error)).into_response(),
    };
    if let Err(error) = factors::confirm_totp(&mut tx, user.user.id, &sealed, &hashes).await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    if let Err(error) = repo::audit::append(
        &mut tx,
        user.audit("auth.2fa_enabled", "user")
            .target(user.user.id.to_string()),
    )
    .await
    {
        return AppError::Internal(error.into()).into_response();
    }
    if let Err(error) = tx.commit().await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    let _ = state
        .kv()
        .del(&format!("auth:totp-pending:{}", user.user.id))
        .await;
    json::ok(json!({ "enabled": true, "recovery_codes": codes })).into_response()
}
