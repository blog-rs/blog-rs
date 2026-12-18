use crate::api::cookies;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;

pub(super) fn is_public_seo_feed(path: &str) -> bool {
    matches!(path, "/rss.xml" | "/en/rss.xml" | "/sitemap-index.xml")
        || path
            .strip_prefix("/sitemap-")
            .and_then(|name| name.strip_suffix(".xml"))
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
}

fn is_private_or_authenticated(request: &Request) -> bool {
    let path = request.uri().path();
    if path.starts_with("/api/v1/auth")
        || path == "/api/v1/users/me"
        || path.starts_with("/api/v1/users/me/")
        || path.starts_with("/api/v1/alerts")
        || path.starts_with("/api/v1/audit-logs")
        || path == "/metrics"
    {
        return true;
    }
    request
        .headers()
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|raw| {
            cookies::get_cookie(raw, cookies::CookieKind::AccessToken.name()).is_some()
                || cookies::get_cookie(raw, cookies::CookieKind::RefreshToken.name()).is_some()
        })
}

/// 给每个响应补齐统一安全响应头与后端防收录标记。
///
/// 除由前端反代供搜索引擎消费的 RSS / Sitemap 外，所有后端端点一律携带
/// `X-Robots-Tag: noindex, nofollow, noarchive, nosnippet, noimageindex`，
/// 确保后端接口与运维端点绝不被搜索引擎收录。
pub async fn security_headers(request: Request, next: Next) -> Response {
    let seo_feed = is_public_seo_feed(request.uri().path());
    let private_response = is_private_or_authenticated(&request);
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=(), payment=(), usb=()"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    if !headers.contains_key(header::CONTENT_SECURITY_POLICY) {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
        );
    }
    if !seo_feed {
        headers.insert(
            HeaderName::from_static("x-robots-tag"),
            HeaderValue::from_static("noindex, nofollow, noarchive, nosnippet, noimageindex"),
        );
    }
    if private_response && !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, private"),
        );
    }
    response
}
