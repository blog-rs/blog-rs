use super::challenge_cookie;
use crate::api::dto::responses as wire;
use crate::api::handlers::setup::map_auth_error;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::auth::email::Mail;
use crate::error::{AppError, AppResult};
use crate::kv::KvStore;
use crate::repo::factors;
use crate::{auth, repo};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

/// `POST /api/v1/auth/2fa/email/send`
/// `POST /api/v1/auth/2fa/email-codes`
#[utoipa::path(
    post,
    path = "/api/v1/auth/2fa/email-codes",
    tag = "auth",
    responses((status = 200, description = "Sent", body = wire::ApiResponse<wire::Sent>))
)]
pub async fn send_email_code(State(state): State<AppState>, headers: HeaderMap) -> Response {
    try_send_email_code(state, headers).await.into_response()
}

async fn try_send_email_code(state: AppState, headers: HeaderMap) -> Result<Response, AppError> {
    if !auth::email::is_configured(&state.config().auth) {
        return Err(AppError::ServiceUnavailable(
            "Email delivery is not configured".to_owned(),
        ));
    }
    let challenge_id = challenge_cookie(&state, &headers)?;
    let user_id = state
        .auth()
        .pending_challenge(&challenge_id, false)
        .await
        .map_err(map_auth_error)?;
    let allowed = factors::load(state.db(), user_id)
        .await
        .map_err(handlers::internal)?
        .is_some_and(|factor| factor.totp_confirmed_at.is_some() && factor.email_enabled);
    if !allowed {
        return Err(AppError::forbidden(
            "Email verification is unavailable for this challenge",
        ));
    }
    let user = repo::users::find_by_id(state.db(), user_id)
        .await
        .map_err(handlers::internal)?
        .filter(|user| user.status == "active")
        .ok_or_else(|| map_auth_error(crate::service::auth::AuthError::ChallengeExpired))?;
    limit_email_codes(&state, user_id).await?;
    use rand::RngExt as _;
    let code = format!("{:06}", rand::rng().random_range(0..1_000_000));
    if state
        .kv()
        .set_ex(
            &format!("auth:email-otp:{challenge_id}"),
            &factors::sha256_hex(&code),
            Duration::from_secs(300),
        )
        .await
        .is_err()
    {
        return Err(AppError::Internal(anyhow::anyhow!(
            "failed to store the email code"
        )));
    }
    if let Err(error) = auth::email::send(
        &state.config().auth,
        &Mail {
            to: user.email,
            subject: "Your sign-in code".to_owned(),
            body: format!("Your sign-in code is {code}. It expires in 5 minutes.\n"),
        },
    )
    .await
    {
        // SMTP 的错误文本可能包含主机名、端口与对端响应，不该回给客户端。
        tracing::error!(error = %error, "failed to send the sign-in code");
        return Err(AppError::ServiceUnavailable(
            "Email delivery is unavailable".to_owned(),
        ));
    }
    Ok(json::ok(json!({ "sent": true })).into_response())
}

async fn limit_email_codes(state: &AppState, user_id: Uuid) -> AppResult<()> {
    let window = Duration::from_secs(60);
    let count = state
        .kv()
        .incr_by(&format!("auth:2fa-email-send:{user_id}"), 1, window)
        .await
        .map_err(handlers::internal)?;
    if count != 1 {
        return Err(AppError::RateLimited {
            retry_after_secs: window.as_secs(),
        });
    }
    let hour = Duration::from_secs(3600);
    let count = state
        .kv()
        .incr_by(&format!("auth:2fa-email-hour:{user_id}"), 1, hour)
        .await
        .map_err(handlers::internal)?;
    if count > 5 {
        return Err(AppError::RateLimited {
            retry_after_secs: hour.as_secs(),
        });
    }
    Ok(())
}
