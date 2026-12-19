use crate::api::AppState;
use crate::api::handlers::setup::client_ip;
use crate::error::AppError;
use crate::kv::KvStore;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::net::SocketAddr;
use std::time::Duration;

/// Apply cluster-wide IP limits to authentication, write, scraping-prone read, and media requests.
pub async fn rate_limit_auth(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let method = request.method();
    let Some((bucket, limit)) = request_limit(method, path) else {
        return next.run(request).await;
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0);
    if let Err(error) = rate_limit_ip(&state, request.headers(), peer, bucket, limit).await {
        return error.into_response();
    }
    next.run(request).await
}

pub(crate) async fn rate_limit_ip(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    peer: Option<SocketAddr>,
    bucket: &str,
    limit: i64,
) -> Result<(), AppError> {
    let ip = client_ip(headers, state, peer).unwrap_or_else(|| "unknown".to_owned());
    let key = format!("http:rate:{bucket}:{ip}");
    let window = Duration::from_secs(60);
    match state.kv().incr_by(&key, 1, window).await {
        Ok(count) if count <= limit => Ok(()),
        Ok(_) => Err(AppError::RateLimited {
            retry_after_secs: window.as_secs(),
        }),
        Err(error) => Err(AppError::Internal(error.into())),
    }
}

fn request_limit<'a>(method: &Method, path: &'a str) -> Option<(&'a str, i64)> {
    Some(match (method, path) {
        (&Method::POST, "/api/v1/setup") => (path, 5),
        (&Method::POST, "/api/v1/auth/2fa/email-codes" | "/api/v1/auth/email-verifications") => {
            (path, 10)
        }
        (&Method::POST, "/api/v1/users") => (path, 10),
        (
            &Method::POST | &Method::PUT | &Method::DELETE,
            "/api/v1/auth/sessions"
            | "/api/v1/auth/sessions/current"
            | "/api/v1/auth/2fa/challenges"
            | "/api/v1/auth/2fa/totp"
            | "/api/v1/auth/2fa/recovery-codes"
            | "/api/v1/auth/email-verifications",
        ) => (path, 30),
        _ => return content_limit(method, path),
    })
}

fn content_limit(method: &Method, path: &str) -> Option<(&'static str, i64)> {
    Some(match (method, path) {
        (&Method::POST, _) if path.starts_with("/api/v1/articles/") && path.ends_with("/views") => {
            // 阅读计数是匿名写操作：不设限的话刷新页面就能无限 +1。
            ("article-view", 60)
        }
        (&Method::GET | &Method::HEAD, _) if path.starts_with("/api/v1/media/") => ("media", 120),
        (&Method::POST | &Method::PUT | &Method::PATCH | &Method::DELETE, _)
            if path.starts_with("/api/v1/") =>
        {
            ("api-write", 60)
        }
        (&Method::GET | &Method::HEAD, _)
            if ["/api/v1/articles", "/api/v1/categories", "/api/v1/pages"]
                .iter()
                .any(|prefix| path.starts_with(prefix)) =>
        {
            ("api-public-read", 240)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn specific_limits_take_precedence_over_general_api_writes() {
        let email = "/api/v1/auth/email-verifications";
        assert_eq!(request_limit(&Method::POST, email), Some((email, 10)));
        assert_eq!(request_limit(&Method::PUT, email), Some((email, 30)));
        assert_eq!(
            request_limit(&Method::PATCH, email),
            Some(("api-write", 60))
        );
        assert_eq!(
            request_limit(&Method::POST, "/api/v1/articles/id/views"),
            Some(("article-view", 60))
        );
        assert_eq!(
            request_limit(&Method::HEAD, "/api/v1/media/id"),
            Some(("media", 120))
        );
        assert_eq!(
            request_limit(&Method::GET, "/api/v1/categories"),
            Some(("api-public-read", 240))
        );
        assert_eq!(request_limit(&Method::GET, "/healthz"), None);
    }
}
