use crate::api::dto::responses as wire;
use crate::api::json;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::auth;
use crate::auth::email::Mail;
use crate::error::AppError;
use crate::kv::KvStore;
use crate::repo::factors;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

/// Token used to verify an email address.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct VerifyEmailBody {
    /// Single-use token from the email.
    pub token: String,
}

/// `PUT /api/v1/auth/email-verifications`
#[utoipa::path(
    put,
    path = "/api/v1/auth/email-verifications",
    tag = "auth",
    request_body = VerifyEmailBody,
    responses((status = 200, description = "Verified", body = wire::ApiResponse<wire::Verified>))
)]
pub async fn verify_email(
    State(state): State<AppState>,
    Json(body): Json<VerifyEmailBody>,
) -> Response {
    let hash = factors::sha256_hex(body.token.trim());
    let Some(user_id) = state
        .kv()
        .get(&format!("auth:verify:{hash}"))
        .await
        .ok()
        .flatten()
    else {
        return AppError::Unauthorized("Verification token is invalid or expired".to_owned())
            .into_response();
    };
    let Ok(uuid) = Uuid::parse_str(&user_id) else {
        return AppError::Unauthorized("Verification token is invalid or expired".to_owned())
            .into_response();
    };
    let mut tx = match state.db().begin().await {
        Ok(tx) => tx,
        Err(error) => return AppError::Internal(anyhow::anyhow!(error)).into_response(),
    };
    if let Err(error) = factors::mark_email_verified(&mut tx, uuid).await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    if let Err(error) = tx.commit().await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    let _ = state.kv().del(&format!("auth:verify:{hash}")).await;
    json::ok(json!({ "verified": true })).into_response()
}

/// `POST /api/v1/auth/email-verifications`
#[utoipa::path(
    post,
    path = "/api/v1/auth/email-verifications",
    tag = "auth",
    responses((status = 200, description = "Sent", body = wire::ApiResponse<wire::Sent>))
)]
pub async fn resend_verification(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if !auth::email::is_configured(&state.config().auth) {
        return AppError::ServiceUnavailable("Email delivery is not configured".to_owned())
            .into_response();
    }
    let key = format!("auth:verify-send:{}", user.user.id);
    let count = match state.kv().incr_by(&key, 1, Duration::from_secs(3600)).await {
        Ok(count) => count,
        Err(error) => return AppError::Internal(error.into()).into_response(),
    };
    if count > 3 {
        return AppError::RateLimited {
            retry_after_secs: 3600,
        }
        .into_response();
    }
    let token = auth::codec::random_token::<32>().0;
    let hash = factors::sha256_hex(&token);
    if let Err(error) = state
        .kv()
        .set_ex(
            &format!("auth:verify:{hash}"),
            &user.user.id.to_string(),
            Duration::from_secs(24 * 3600),
        )
        .await
    {
        return AppError::Internal(error.into()).into_response();
    }
    let link = format!(
        "{}/verify-email?token={token}",
        state.config().auth.public_base_url.trim_end_matches('/')
    );
    if let Err(error) = auth::email::send(
        &state.config().auth,
        &Mail {
            to: user.user.email.clone(),
            subject: "Verify your email".to_owned(),
            body: format!("Open this link to verify your email:\n{link}\n"),
        },
    )
    .await
    {
        // SMTP 的错误文本可能包含主机名、端口与对端响应，不该回给客户端。
        tracing::error!(error = %error, "failed to send the verification email");
        return AppError::ServiceUnavailable("Email delivery is unavailable".to_owned())
            .into_response();
    }
    json::ok(json!({ "sent": true })).into_response()
}
