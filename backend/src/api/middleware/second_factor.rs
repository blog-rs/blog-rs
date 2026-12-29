use crate::error::AppError;
use axum::extract::Request;
use axum::http::{Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// 策略要求两步验证、但还没登记时，只放行绑定、登出和公开阅读。
pub async fn require_second_factor(
    axum::extract::State(state): axum::extract::State<crate::api::AppState>,
    request: Request,
    next: Next,
) -> Response {
    let policy = state.config().auth.two_factor_policy.as_str();
    if policy == "off" || second_factor_allowed(request.method(), request.uri().path()) {
        return next.run(request).await;
    }
    let cookie = request
        .headers()
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let name = crate::api::cookies::CookieKind::AccessToken.name(state.config().auth.cookie_secure);
    let Some(access) = crate::api::cookies::get_cookie(cookie, name) else {
        return next.run(request).await;
    };
    let Ok(claims) = state.auth().verify_access_token(&access) else {
        return next.run(request).await;
    };
    let Ok(user_id) = uuid::Uuid::parse_str(&claims.sub) else {
        return next.run(request).await;
    };
    let forced = if policy == "all" {
        true
    } else {
        match state.auth().find_user(user_id).await {
            Ok(Some(user)) => crate::auth::two_factor_required(policy, user.is_admin),
            Ok(None) => false,
            Err(error) => return AppError::Internal(error.into()).into_response(),
        }
    };
    if !forced {
        return next.run(request).await;
    }
    let enrolled = crate::repo::factors::load(state.db(), user_id)
        .await
        .ok()
        .flatten()
        .and_then(|row| row.totp_confirmed_at)
        .is_some();
    if enrolled {
        return next.run(request).await;
    }
    crate::error::AppError::TwoFactorEnrollmentRequired.into_response()
}

fn second_factor_allowed(method: &axum::http::Method, path: &str) -> bool {
    const EXACT: &[&str] = &[
        "/api/v1/users/me",
        "/api/v1/auth/2fa/totp",
        "/api/v1/auth/sessions/current",
        "/api/v1/auth/sessions",
        "/healthz",
        "/readyz",
        "/robots.txt",
        "/openapi.json",
        "/rss.xml",
        "/en/rss.xml",
    ];
    if EXACT.contains(&path) || path.starts_with("/sitemap-") {
        return true;
    }
    let records_view = path
        .strip_prefix("/api/v1/articles/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(article, action)| !article.is_empty() && action == "views");
    (method == Method::POST && records_view)
        || method == Method::GET
            && (path.starts_with("/api/v1/articles")
                || path.starts_with("/api/v1/pages")
                || path.starts_with("/api/v1/categories")
                || path.starts_with("/api/v1/settings")
                || path.starts_with("/api/v1/media/"))
}
