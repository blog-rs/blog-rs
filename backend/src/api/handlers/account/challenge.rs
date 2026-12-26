use super::{challenge_cookie, invalid_code, seal_key};
use crate::api::dto::auth::LoginStatus;
use crate::api::handlers::auth::session_response;
use crate::api::handlers::setup::{client_ip, map_auth_error, request_id};
use crate::api::state::AppState;
use crate::auth;
use crate::auth::totp;
use crate::error::{AppError, AppResult};
use crate::kv::KvStore;
use crate::repo::factors;
use axum::Json;
use axum::extract::{ConnectInfo, Extension, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::net::SocketAddr;
use std::time::Duration;
use uuid::Uuid;

/// Proof of a second factor for a pending sign-in.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ChallengeBody {
    /// `totp`, `email` or `recovery_code`.
    pub method: String,
    /// The code.
    pub code: String,
    /// Ignored. Trusted devices are not stored.
    #[serde(default)]
    pub trust_device: bool,
}

/// `POST /api/v1/auth/2fa/challenges`
#[utoipa::path(post, path = "/api/v1/auth/2fa/challenges", tag = "auth", responses((status = 200, description = "Session established")))]
pub async fn challenge(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<ChallengeBody>,
) -> Response {
    let user_id = match verify_challenge(&state, &headers, &body).await {
        Ok(id) => id,
        Err(error) => return error.into_response(),
    };
    let peer = peer.map(|Extension(ConnectInfo(peer))| peer);
    let ip = client_ip(&headers, &state, peer);
    match state
        .auth()
        .issue_session(user_id, ip, request_id(&headers))
        .await
    {
        Ok(success) => session_response(&state, &success, LoginStatus::Authenticated),
        Err(error) => map_auth_error(error).into_response(),
    }
}

async fn verify_challenge(
    state: &AppState,
    headers: &HeaderMap,
    body: &ChallengeBody,
) -> AppResult<Uuid> {
    let id = challenge_cookie(headers)?;
    let user_id = state
        .auth()
        .pending_challenge(&id, true)
        .await
        .map_err(map_auth_error)?;
    let window = Duration::from_secs(300);
    if state
        .kv()
        .incr_by(&format!("auth:2fa-user-attempts:{user_id}"), 1, window)
        .await
        .map_err(|error| AppError::Internal(error.into()))?
        > 15
    {
        return Err(AppError::RateLimited {
            retry_after_secs: window.as_secs(),
        });
    }
    let factor = factors::load(state.db(), user_id)
        .await
        .map_err(|error| AppError::Internal(error.into()))?
        .filter(|factor| factor.totp_confirmed_at.is_some())
        .ok_or_else(invalid_code)?;
    let mut recovery = None;
    let verified = match body.method.as_str() {
        "totp" => factor
            .totp_secret_enc
            .as_deref()
            .and_then(|sealed| totp::open(&seal_key(state), sealed))
            .is_some_and(|secret| {
                totp::accept(
                    &secret,
                    &body.code,
                    jiff::Timestamp::now().as_second().max(0) as u64,
                )
            }),
        "recovery_code" => {
            let mut tx = state
                .db()
                .begin()
                .await
                .map_err(|error| AppError::Internal(error.into()))?;
            let used = factors::consume_recovery(&mut tx, user_id, &body.code)
                .await
                .map_err(|error| AppError::Internal(error.into()))?;
            recovery = Some(tx);
            used
        }
        "email" if factor.email_enabled => {
            let stored = state
                .kv()
                .get(&format!("auth:email-otp:{id}"))
                .await
                .map_err(|error| AppError::Internal(error.into()))?;
            let actual = factors::sha256_hex(body.code.trim());
            stored.is_some_and(|hash| {
                auth::codec::constant_time_eq(hash.as_bytes(), actual.as_bytes())
            })
        }
        _ => false,
    };
    if !verified {
        return Err(invalid_code());
    }
    state
        .auth()
        .consume_challenge(&id)
        .await
        .map_err(map_auth_error)?;
    if let Some(tx) = recovery {
        tx.commit()
            .await
            .map_err(|error| AppError::Internal(error.into()))?;
    }
    Ok(user_id)
}
