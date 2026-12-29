use crate::api::dto::responses as wire;
use crate::api::handlers::setup::{client_ip, map_auth_error, request_id};
use crate::api::middleware::rate_limit_ip;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::auth::email::Mail;
use crate::error::AppError;
use crate::kv::KvStore;
use crate::repo::{catalog, factors};
use crate::service::auth::validate_registration;
use crate::{auth, repo};
use axum::Json;
use axum::extract::{ConnectInfo, Extension, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;
use std::time::Duration;
use uuid::Uuid;

/// Credentials for a new local account.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct RegisterRequest {
    /// Username.
    pub username: String,
    /// Email address.
    pub email: String,
    /// Password, at least 12 characters.
    pub password: String,
}

/// `POST /api/v1/users`
#[utoipa::path(
    post,
    path = "/api/v1/users",
    tag = "users",
    request_body = RegisterRequest,
    responses((status = 201, description = "Registered", body = wire::ApiResponse<wire::Registered>))
)]
pub async fn register(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> Response {
    try_register(
        state,
        headers,
        peer.map(|Extension(ConnectInfo(peer))| peer),
        body,
    )
    .await
    .into_response()
}

async fn try_register(
    state: AppState,
    headers: HeaderMap,
    peer: Option<SocketAddr>,
    body: RegisterRequest,
) -> Result<Response, AppError> {
    let settings = catalog::list_settings(state.db())
        .await
        .map_err(handlers::internal)?;
    let setting = |name: &str| {
        settings
            .iter()
            .find(|row| row.key == name)
            .map(|row| &row.value)
    };
    if setting("registration.enabled").and_then(|value| value.as_bool()) != Some(true) {
        return Err(AppError::forbidden("registration is closed"));
    }
    rate_limit_ip(&state, &headers, peer, "/api/v1/users", 10).await?;
    validate_registration(&body.username, &body.email, &body.password).map_err(map_auth_error)?;
    let group = setting("registration.default_group")
        .and_then(|value| value.as_str())
        .filter(|group| matches!(*group, "reader" | "member"))
        .unwrap_or("reader");
    let email_on = auth::email::is_configured(&state.config().auth)
        && setting("registration.require_email_verification").and_then(|value| value.as_bool())
            == Some(true);
    let hash = state
        .auth()
        .hash_password(&body.password)
        .await
        .map_err(map_auth_error)?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    let user_id = repo::users::insert_user(
        &mut tx,
        &body.username,
        &body.email,
        &hash,
        &body.username,
        group,
    )
    .await
    .map_err(|error| {
        if error.is_conflict() {
            AppError::Conflict("username or email is already taken".to_owned())
        } else {
            handlers::internal(error)
        }
    })?;
    let mut entry = repo::audit::AuditEntry::new("user.created", "user")
        .actor(user_id)
        .target(user_id.to_string());
    entry.ip = client_ip(&headers, &state, peer);
    entry.request_id = request_id(&headers);
    repo::audit::append(&mut tx, entry)
        .await
        .map_err(handlers::internal)?;
    if !email_on {
        factors::mark_email_verified(&mut tx, user_id)
            .await
            .map_err(handlers::internal)?;
    }
    tx.commit().await.map_err(handlers::internal)?;
    if email_on {
        send_initial_verification(&state, user_id, body.email).await;
    }
    Ok((
        axum::http::StatusCode::CREATED,
        json::ok(json!({
            "user_id": user_id,
            "group": group,
            "email_verification_required": email_on,
        })),
    )
        .into_response())
}

async fn send_initial_verification(state: &AppState, user_id: Uuid, email: String) {
    let token = auth::codec::random_token::<32>().0;
    let hash = factors::sha256_hex(&token);
    match state
        .kv()
        .set_ex(
            &format!("auth:verify:{hash}"),
            &user_id.to_string(),
            Duration::from_secs(24 * 3600),
        )
        .await
    {
        Ok(()) => {
            let link = format!(
                "{}/verify-email?token={token}",
                state.config().auth.public_base_url.trim_end_matches('/')
            );
            if let Err(error) = auth::email::send(
                &state.config().auth,
                &Mail {
                    to: email,
                    subject: "Verify your email".to_owned(),
                    body: format!("Open this link to verify your email:\n{link}\n"),
                },
            )
            .await
            {
                tracing::warn!(%user_id, %error, "could not send the initial verification email");
            }
        }
        Err(error) => {
            tracing::error!(%user_id, %error, "could not store the initial verification token")
        }
    }
}
