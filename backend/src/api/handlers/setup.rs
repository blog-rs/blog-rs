//! 初始化引导端点。
//!
//! 站点未初始化时，除白名单以外的所有端点都应当返回 503（门禁中间件见后续阶段）。
//! 本模块只实现规格书 §5 明确列出的两个端点。

use std::net::{IpAddr, SocketAddr};

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::api::dto::auth::{SetupRequest, SetupResultData, SetupStatusData};
use crate::api::json;
use crate::api::state::AppState;
use crate::config::HttpConfig;
use crate::error::{AppError, FieldError};
use crate::service::auth::AuthError;

/// 把服务层错误映射成 HTTP 错误。
///
/// 映射规则（对应 DESIGN §5 的错误码表）：
/// * 已初始化 → **410 Gone**（永久，不是 409；规格书 §9.5）
/// * token 无效 → 401（不告诉客户端"token 过期"还是"token 错"）
/// * 用户名/邮箱冲突 → 409
/// * 字段校验 → 422 且**带精确字段名**，前端要据此挂到表单字段上
pub fn map_auth_error(error: AuthError) -> AppError {
    match error {
        AuthError::AlreadyInitialised => AppError::Gone(
            "The site has already been initialised; the setup endpoint is permanently closed"
                .to_owned(),
        ),
        AuthError::SetupRace => {
            AppError::Conflict("Another request completed setup first".to_owned())
        }
        AuthError::InvalidBootstrapToken => {
            AppError::Unauthorized("Invalid bootstrap token".to_owned())
        }
        AuthError::Conflict => {
            AppError::Conflict("The username or email is already taken".to_owned())
        }
        AuthError::Validation { field, message } => AppError::Validation(vec![FieldError {
            field: field.to_owned(),
            message,
        }]),
        AuthError::RegistrationClosed => AppError::forbidden("registration is closed"),
        AuthError::EmailNotConfigured => {
            AppError::ServiceUnavailable("Email delivery is not configured".to_owned())
        }
        session_error @ (AuthError::InvalidCredentials
        | AuthError::RateLimited
        | AuthError::PasswordBusy
        | AuthError::ChallengeExpired
        | AuthError::AccountBanned { .. }
        | AuthError::RefreshRejected(_)
        | AuthError::Internal(_)) => map_session_error(session_error),
    }
}

fn map_session_error(error: AuthError) -> AppError {
    match error {
        AuthError::InvalidCredentials => {
            // 统一文案：不区分"用户不存在"与"密码错误"
            AppError::Unauthorized("Invalid username or password".to_owned())
        }
        AuthError::RateLimited => AppError::RateLimited {
            retry_after_secs: 900,
        },
        AuthError::PasswordBusy => AppError::RateLimited {
            retry_after_secs: 1,
        },
        AuthError::ChallengeExpired => {
            AppError::Unauthorized("Two-factor challenge expired".to_owned())
        }
        AuthError::AccountBanned { until, reason } => AppError::AccountBanned { until, reason },
        AuthError::RefreshRejected(rejection) => {
            tracing::debug!(reason = %rejection, "refresh token rejected");
            AppError::Unauthorized("Session is no longer valid".to_owned())
        }
        AuthError::Internal(detail) => {
            // 真实原因只进日志；响应里是通用文案
            AppError::Internal(anyhow::anyhow!(detail))
        }
        other => AppError::Internal(anyhow::anyhow!(other)),
    }
}

/// 取客户端 IP。
///
/// **只在配置了可信代理时才采信 `X-Forwarded-For`**（DESIGN §10.7）；
/// 否则任何人都能伪造它来绕过限流、污染审计日志。
pub fn client_ip(
    headers: &HeaderMap,
    state: &AppState,
    peer: Option<SocketAddr>,
) -> Option<String> {
    peer.map(|addr| peer_or_forwarded_ip(headers, &state.config().http, addr.ip()).to_string())
}

pub(crate) fn peer_or_forwarded_ip(
    headers: &HeaderMap,
    config: &HttpConfig,
    peer: IpAddr,
) -> IpAddr {
    let trusted = |ip| config.trusted_proxies.iter().any(|net| net.contains(&ip));
    let peer = peer.to_canonical();
    let mut client = peer;
    if config.trust_forwarded_headers {
        for value in headers.get_all("x-forwarded-for").iter().rev() {
            if !trusted(client) {
                return client;
            }
            let Ok(value) = value.to_str() else {
                return peer;
            };
            for hop in value.rsplit(',') {
                if !trusted(client) {
                    return client;
                }
                let Ok(address) = hop.trim().parse::<IpAddr>() else {
                    return peer;
                };
                client = address.to_canonical();
            }
        }
    }
    client
}

/// 取请求 id（由 SetRequestIdLayer 注入）。
pub fn request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned)
}

/// `GET /api/v1/setup`
#[utoipa::path(
    get,
    path = "/api/v1/setup",
    tag = "setup",
    summary = "Bootstrap status",
    description = "Reports whether the one-time bootstrap has completed. Available without authentication so the frontend can redirect to the setup wizard.",
    responses(
        (status = 200, description = "Current bootstrap status", body = json::ApiResponse<SetupStatusData>)
    )
)]
pub async fn status(State(state): State<AppState>) -> Response {
    match state.auth().setup_status().await {
        Ok(status) => json::ok(SetupStatusData {
            setup_completed: status.setup_completed,
            setup_available: !status.setup_completed,
        })
        .into_response(),
        Err(error) => map_auth_error(error).into_response(),
    }
}

/// `POST /api/v1/setup`
#[utoipa::path(
    post,
    path = "/api/v1/setup",
    tag = "setup",
    summary = "Complete the one-time bootstrap",
    description = "Creates the single site-wide `root` account. Requires the one-time bootstrap token. An exact keyed retry can replay the sanitized 201 result for 24 hours. A competing setup attempt receives 409 if it loses the transaction race, or 410 if already initialized.",
    params(("Idempotency-Key" = Option<String>, Header, description = "Key for replay of this exact setup request")),
    request_body = SetupRequest,
    responses(
        (status = 201, description = "Root account created", body = json::ApiResponse<SetupResultData>),
        (status = 401, description = "Missing or invalid bootstrap token", body = crate::error::ProblemDetails),
        (status = 409, description = "Another request completed the bootstrap first", body = crate::error::ProblemDetails),
        (status = 410, description = "Site already initialised", body = crate::error::ProblemDetails),
        (status = 422, description = "Field validation failed", body = crate::error::ProblemDetails)
    )
)]
pub async fn complete(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<SetupRequest>,
) -> Response {
    let ip = client_ip(&headers, &state, Some(peer));
    let rid = request_id(&headers);

    let request = match crate::api::idempotency::setup_request(
        &headers,
        state.config().auth.jwt_secret.expose().as_bytes(),
        &(&body.token, &body.username, &body.email, &body.password),
    ) {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    let result = state
        .auth()
        .setup(
            crate::service::auth::SetupInput {
                token: &body.token,
                username: &body.username,
                email: &body.email,
                password: &body.password,
            },
            request.as_ref(),
            ip,
            rid,
        )
        .await;

    match result {
        Ok(result) => {
            let payload = json::ok(SetupResultData {
                user_id: result.user_id,
                username: result.username,
                group: result.group,
            });
            (StatusCode::CREATED, payload).into_response()
        }
        Err(error) => map_auth_error(error).into_response(),
    }
}

/// 未初始化门禁的白名单（规格书 §9.1）。
///
/// 未完成初始化时，白名单以外的**所有**端点返回 503 —— 避免未初始化的站点被误用。
/// 运维端点（`/healthz` `/readyz` `/openapi.json`）也必须在白名单里，
/// 否则容器健康检查会失败、K8s 会把实例反复重启。
const INIT_GATE_ALLOWLIST: &[&str] = &[
    "/healthz",
    "/readyz",
    "/robots.txt",
    "/openapi.json",
    "/api/v1/setup",
];

/// 未初始化门禁中间件。
pub async fn require_initialised(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path();

    // 白名单直接放行，连数据库都不用查（健康检查是最热的路径之一）
    if INIT_GATE_ALLOWLIST.contains(&path) {
        return next.run(request).await;
    }

    match state.auth().setup_status().await {
        Ok(status) if !status.setup_completed => AppError::ServiceUnavailable(
            "The site has not been initialised yet; complete POST /api/v1/setup first".to_owned(),
        )
        .into_response(),
        Ok(_) => next.run(request).await,
        Err(error) => {
            tracing::error!(error = %error, "bootstrap status check failed");
            // fail-closed：查不出状态时宁可 503，也不放行
            AppError::ServiceUnavailable("Cannot determine bootstrap status".to_owned())
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_chain_stops_at_the_first_untrusted_hop() {
        let config = HttpConfig {
            ci_token_sha256: None,
            ci_reads_per_minute: 1200,
            bind: "127.0.0.1:8080".parse().unwrap(),
            body_limit_bytes: 1024,
            request_timeout_secs: 10,
            shutdown_timeout_secs: 10,
            trusted_proxies: vec!["10.0.0.0/8".parse().unwrap()],
            trust_forwarded_headers: true,
            blocked_ips: Vec::new(),
        };
        let mut headers = HeaderMap::new();
        headers.append(
            "x-forwarded-for",
            "192.0.2.45, 198.51.100.7".parse().unwrap(),
        );
        headers.append("x-forwarded-for", "10.0.0.8".parse().unwrap());
        assert_eq!(
            peer_or_forwarded_ip(&headers, &config, "10.0.0.1".parse().unwrap()),
            "198.51.100.7".parse::<IpAddr>().unwrap()
        );
        assert_eq!(
            peer_or_forwarded_ip(&headers, &config, "203.0.113.1".parse().unwrap()),
            "203.0.113.1".parse::<IpAddr>().unwrap()
        );
        headers.append("x-forwarded-for", "invalid".parse().unwrap());
        assert_eq!(
            peer_or_forwarded_ip(&headers, &config, "10.0.0.1".parse().unwrap()),
            "10.0.0.1".parse::<IpAddr>().unwrap()
        );
    }
}
