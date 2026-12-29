use crate::api::AppState;
use crate::error::AppError;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// 所有非开发环境写操作必须来自配置的站点，并携带同源 Fetch Metadata。
pub async fn browser_guard(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if !matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        return next.run(request).await;
    }

    let headers = request.headers();
    let site = headers.get_all("sec-fetch-site");
    let same_site =
        site.iter().count() == 1 && site.iter().next().is_some_and(|v| v == "same-origin");
    // Only fall back to Referer when Origin is absent, never when it is invalid.
    let source = if headers.contains_key(header::ORIGIN) {
        let origins = headers.get_all(header::ORIGIN);
        origins
            .iter()
            .next()
            .filter(|_| origins.iter().count() == 1)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| extract_origin(raw).filter(|origin| origin.eq_ignore_ascii_case(raw)))
    } else {
        let refs = headers.get_all(header::REFERER);
        refs.iter()
            .next()
            .filter(|_| refs.iter().count() == 1)
            .and_then(|v| v.to_str().ok())
            .and_then(extract_origin)
    };
    let configured = extract_origin(&state.config().auth.public_base_url);
    if !state.config().app.dev_mode && (!same_site || source.is_none() || source != configured) {
        metrics::counter!("blog_security_rejections_total", "reason" => "origin").increment(1);
        tracing::warn!(path = %request.uri().path(), "missing or untrusted browser origin");
        return AppError::forbidden("same-origin request required").into_response();
    }

    next.run(request).await
}

/// 从 URL 中提取标准 `scheme://host[:port]`（小写）。
pub(crate) fn extract_origin(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

/// 判断给定 Origin/Referer 来源是否属于本站同源。
pub(crate) fn origin_is_allowed(presented: &str, headers: &HeaderMap, state: &AppState) -> bool {
    let Some(presented) = extract_origin(presented) else {
        return false;
    };
    if let Some(configured) = extract_origin(&state.config().auth.public_base_url)
        && presented == configured
    {
        return true;
    }
    if let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let proto = if state.config().http.trust_forwarded_headers {
            headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| matches!(*value, "http" | "https"))
        } else {
            None
        }
        .unwrap_or(if state.config().auth.cookie_secure {
            "https"
        } else {
            "http"
        });
        if let Some(effective) = extract_origin(&format!("{proto}://{host}"))
            && presented == effective
        {
            return true;
        }
    }
    false
}

/// 校验媒体防盗链：阻止外部站点直接嵌入本站上传的媒体文件。
///
/// 无 `Referer` 的直接访问按指标统计后放行；携带外站 `Referer` 或 `Sec-Fetch-Site: cross-site`
/// 时在非 dev 模式下返回 403。
pub(crate) fn check_media_hotlink(headers: &HeaderMap, state: &AppState) -> Result<(), AppError> {
    let dev_mode = state.config().app.dev_mode;

    if let Some(site) = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        && site == "cross-site"
        && !dev_mode
    {
        metrics::counter!("blog_security_rejections_total", "reason" => "hotlink").increment(1);
        return Err(AppError::forbidden("media hotlinking is not allowed"));
    }

    match headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        None => {
            metrics::counter!("blog_media_referer_missing_total").increment(1);
            Ok(())
        }
        Some(referer) => {
            if origin_is_allowed(referer, headers, state) || dev_mode {
                Ok(())
            } else {
                metrics::counter!("blog_security_rejections_total", "reason" => "hotlink")
                    .increment(1);
                tracing::warn!(referer = %referer, "blocked cross-origin media hotlink");
                Err(AppError::forbidden("media hotlinking is not allowed"))
            }
        }
    }
}
