//! 认证端点。

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{
    api::{
        cookies::{self, CookieKind},
        dto::auth::{LoginData, LoginRequest, LoginStatus, LogoutAllData, UserData},
        json,
        middleware::auth::CurrentUser,
        state::AppState,
    },
    error::AppError,
    service::auth::{LoginOutcome, LoginSuccess},
};

use super::setup::{client_ip, map_auth_error, request_id};

/// 组装用户 DTO。
///
/// `permissions` 是**已解析的最终权限集合**——前端据此渲染菜单。
/// 文档里必须写清楚：隐藏控件不等于授权，服务端会独立再判一次。
fn user_data(success: &LoginSuccess) -> UserData {
    UserData {
        id: success.user.id,
        username: success.user.username.clone(),
        email: success.user.email.clone(),
        display_name: success.user.display_name.clone(),
        avatar_url: success.user.avatar_url.clone(),
        bio: success.user.bio.clone(),
        group: success.user.group_key.clone(),
        is_admin: success.user.is_admin,
        status: success.user.status.clone(),
        timezone: success.user.timezone.clone(),
        permissions: crate::api::dto::auth::PermissionMatrix::from(success.principal.permissions),
        email_verified_at: success.user.email_verified_at,
        last_login_at: success.user.last_login_at,
        created_at: success.user.created_at,
        two_factor: Some(crate::api::dto::auth::TwoFactorState {
            totp_enabled: success.totp_enabled,
            email_enabled: false,
        }),
    }
}

/// 把三个 Cookie 挂到响应上。
pub(crate) fn attach_session_cookies(
    mut response: Response,
    state: &AppState,
    access_token: &str,
    refresh_token: &str,
    csrf_token: &str,
    access_ttl: u64,
    refresh_ttl: u64,
) -> Response {
    let secure = state.config().auth.cookie_secure;

    // 用 append 而不是 insert：一个响应里有多个 Set-Cookie，必须各自成行
    let mut values = vec![
        cookies::set_cookie(CookieKind::AccessToken, access_token, access_ttl, secure),
        cookies::set_cookie(CookieKind::RefreshToken, refresh_token, refresh_ttl, secure),
        cookies::set_cookie(CookieKind::CsrfToken, csrf_token, refresh_ttl, secure),
    ];
    // 改名之前留下的旧名字顺手过期，避免前端把它们当成「可能已登录」。
    if secure {
        for kind in [
            CookieKind::AccessToken,
            CookieKind::RefreshToken,
            CookieKind::CsrfToken,
        ] {
            values.extend(cookies::clear_cookies(kind, secure).into_iter().skip(1));
        }
    }
    for value in values {
        if let Ok(header_value) = header::HeaderValue::from_str(&value) {
            response
                .headers_mut()
                .append(header::SET_COOKIE, header_value);
        } else {
            // Cookie 值里出现非法字符属于编程错误（我们的令牌是 hex，不可能）
            tracing::error!("failed to build a Set-Cookie header");
        }
    }
    response
}

/// 清除三个会话 Cookie。
fn clear_session_cookies(mut response: Response, state: &AppState) -> Response {
    let secure = state.config().auth.cookie_secure;
    for kind in [
        CookieKind::AccessToken,
        CookieKind::RefreshToken,
        CookieKind::CsrfToken,
        CookieKind::TwoFactorChallenge,
    ] {
        for cookie in cookies::clear_cookies(kind, secure) {
            if let Ok(value) = header::HeaderValue::from_str(&cookie) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
        }
    }
    response
}

/// `POST /api/v1/auth/sessions`
#[utoipa::path(
    post,
    path = "/api/v1/auth/sessions",
    tag = "auth",
    summary = "Create a session (log in)",
    description = "Verifies credentials and establishes a session. On success three cookies are set: `access_token` and `refresh_token` (HttpOnly) plus `csrf_token` (readable by the frontend); when cookies are `Secure` (everything outside dev mode) the names carry the `__Host-` / `__Secure-` prefixes, see API.md section 1.4. A failed login always returns the same response whether or not the account exists, so accounts cannot be enumerated. Forced two-factor enrollment is decided by the configured policy and the account's admin flag, not by its group label.",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Session established", body = json::ApiResponse<LoginData>),
        (status = 401, description = "Invalid credentials", body = crate::error::ProblemDetails),
        (status = 403, description = "Account banned", body = crate::error::ProblemDetails)
    )
)]
pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Response {
    let ip = client_ip(&headers, &state, Some(peer));
    let rid = request_id(&headers);

    match state
        .auth()
        .login(
            &body.username,
            &body.password,
            ip,
            rid,
            &state.config().auth.two_factor_policy,
        )
        .await
    {
        Ok(LoginOutcome::Session(success)) => {
            session_response(&state, &success, LoginStatus::Authenticated)
        }
        Ok(LoginOutcome::Enrollment(success)) => {
            session_response(&state, &success, LoginStatus::TwoFactorEnrollmentRequired)
        }
        Ok(LoginOutcome::TwoFactor {
            challenge_id,
            methods,
        }) => {
            let data = LoginData {
                status: LoginStatus::TwoFactorRequired,
                user: None,
                csrf_token: None,
                challenge_id: Some(challenge_id.clone()),
                methods: Some(methods),
                expires_in: 300,
            };
            let mut response = json::ok(data).into_response();
            let cookie = cookies::set_cookie(
                CookieKind::TwoFactorChallenge,
                &challenge_id,
                300,
                state.config().auth.cookie_secure,
            );
            if let Ok(value) = header::HeaderValue::from_str(&cookie) {
                response.headers_mut().insert(header::SET_COOKIE, value);
            }
            response
        }
        Err(error) => map_auth_error(error).into_response(),
    }
}

pub(crate) fn session_response(
    state: &AppState,
    success: &LoginSuccess,
    status: LoginStatus,
) -> Response {
    let data = LoginData {
        status,
        user: Some(user_data(success)),
        csrf_token: Some(success.csrf_token.clone()),
        challenge_id: None,
        methods: None,
        expires_in: success.expires_in,
    };
    let response = json::ok(data).into_response();
    attach_session_cookies(
        response,
        state,
        &success.access_token,
        &success.refresh_token,
        &success.csrf_token,
        success.expires_in,
        state.config().auth.refresh_ttl_secs,
    )
}

/// `PUT /api/v1/auth/sessions/current`
#[utoipa::path(
    put,
    path = "/api/v1/auth/sessions/current",
    tag = "auth",
    summary = "Rotate the current session",
    description = "Exchanges the refresh-token cookie for a fresh session. The presented token is invalidated immediately (one-time rotation). If an already-rotated token is presented again it is treated as a leak: every session of that user is revoked and an audit record is written.",
    responses(
        (status = 200, description = "Session rotated", body = json::ApiResponse<LoginData>),
        (status = 401, description = "Refresh token missing, unknown or reused", body = crate::error::ProblemDetails)
    )
)]
pub async fn refresh(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let raw_cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();

    let Some(presented) = cookies::get_cookie(
        raw_cookie,
        CookieKind::RefreshToken.name(state.config().auth.cookie_secure),
    ) else {
        return AppError::Unauthorized("No session to refresh".to_owned()).into_response();
    };

    // 令牌格式是 "<token_id>.<secret>"，token_id 就是该会话在 Valkey 里的键的一部分。
    // 但刷新时还需要 user_id 才能定位键——它编码在 access token 里。
    // access token 可能已过期，所以这里从 refresh 令牌本身无法反查 user_id，
    // 改用「先按 access token 的 sub 定位；若已过期则要求客户端重新登录」是不合适的。
    //
    // 因此 refresh 令牌的 token_id 前缀里隐含了会话索引：见 AuthService::refresh 的实现，
    // 它通过 Valkey 里的反向索引查找 user_id。
    let Some(token_id) = presented.split_once('.').map(|(id, _)| id) else {
        return AppError::Unauthorized("Malformed session token".to_owned()).into_response();
    };

    let user_id = match state.auth().lookup_session_user(token_id).await {
        Ok(Some(user_id)) => user_id,
        Ok(None) => {
            return AppError::Unauthorized("Session is no longer valid".to_owned()).into_response();
        }
        Err(error) => {
            tracing::error!(error = %error, "session lookup failed");
            return AppError::Internal(anyhow::anyhow!("session lookup failed")).into_response();
        }
    };

    match state.auth().refresh(&user_id, &presented).await {
        Ok(success) => {
            let data = LoginData {
                status: LoginStatus::Authenticated,
                user: Some(user_data(&success)),
                csrf_token: Some(success.csrf_token.clone()),
                challenge_id: None,
                methods: None,
                expires_in: success.expires_in,
            };
            let response = json::ok(data).into_response();
            attach_session_cookies(
                response,
                &state,
                &success.access_token,
                &success.refresh_token,
                &success.csrf_token,
                success.expires_in,
                state.config().auth.refresh_ttl_secs,
            )
        }
        Err(error) => map_auth_error(error).into_response(),
    }
}

/// `DELETE /api/v1/auth/sessions/current`
#[utoipa::path(
    delete,
    path = "/api/v1/auth/sessions/current",
    tag = "auth",
    summary = "Delete the current session (log out)",
    description = "Revokes the current refresh token and clears all session cookies.",
    responses(
        (status = 204, description = "Logged out"),
        (status = 401, description = "Not authenticated", body = crate::error::ProblemDetails)
    )
)]
pub async fn logout(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }

    let refresh = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| {
            cookies::get_cookie(
                raw,
                CookieKind::RefreshToken.name(state.config().auth.cookie_secure),
            )
        });
    let refresh_id = refresh
        .as_deref()
        .and_then(|token| token.split_once('.').map(|(id, _)| id));
    if let Err(error) = state
        .auth()
        .logout(&user.user.id.to_string(), &user.token_id, refresh_id)
        .await
    {
        return map_auth_error(error).into_response();
    }

    let response = StatusCode::NO_CONTENT.into_response();
    clear_session_cookies(response, &state)
}

/// `DELETE /api/v1/auth/sessions`
#[utoipa::path(
    delete,
    path = "/api/v1/auth/sessions",
    tag = "auth",
    summary = "Delete all sessions (log out every device)",
    description = "Revokes all sessions of the current user (refresh tokens and, via the session-version check, all existing access tokens). Clears the caller's cookies.",
    responses(
        (status = 200, description = "All sessions revoked", body = json::ApiResponse<LogoutAllData>),
        (status = 401, description = "Not authenticated", body = crate::error::ProblemDetails)
    )
)]
pub async fn logout_all(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }

    match state.auth().logout_all(&user.user.id.to_string()).await {
        Ok(revoked) => {
            tracing::info!(user_id = %user.user.id, revoked, "logged out of all sessions");
            let response = json::ok(LogoutAllData {
                revoked_sessions: revoked,
            })
            .into_response();
            clear_session_cookies(response, &state)
        }
        Err(error) => map_auth_error(error).into_response(),
    }
}

/// `GET /api/v1/users/me`
#[utoipa::path(
    get,
    path = "/api/v1/users/me",
    tag = "users",
    summary = "Current user",
    description = "Returns the authenticated user together with the `group` label, the `is_admin` flag and the content permission matrix (`permissions`).",
    responses(
        (status = 200, description = "Current user", body = json::ApiResponse<UserData>),
        (status = 401, description = "Not authenticated", body = crate::error::ProblemDetails)
    )
)]
pub async fn me(State(state): State<AppState>, user: CurrentUser) -> Response {
    // 权限来自已解析的 principal。
    let data = UserData {
        id: user.user.id,
        username: user.user.username.clone(),
        email: user.user.email.clone(),
        display_name: user.user.display_name.clone(),
        avatar_url: user.user.avatar_url.clone(),
        bio: user.user.bio.clone(),
        group: user.user.group_key.clone(),
        is_admin: user.user.is_admin,
        status: user.user.status.clone(),
        timezone: user.user.timezone.clone(),
        permissions: crate::api::dto::auth::PermissionMatrix::from(user.principal.permissions),
        email_verified_at: user.user.email_verified_at,
        last_login_at: user.user.last_login_at,
        created_at: user.user.created_at,
        two_factor: crate::repo::factors::load(state.db(), user.user.id)
            .await
            .ok()
            .flatten()
            .map(|row| crate::api::dto::auth::TwoFactorState {
                totp_enabled: row.totp_confirmed_at.is_some(),
                email_enabled: row.email_enabled,
            })
            .or(Some(crate::api::dto::auth::TwoFactorState {
                totp_enabled: false,
                email_enabled: false,
            })),
    };

    json::ok(data).into_response()
}
