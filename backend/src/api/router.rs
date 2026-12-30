//! 路由装配。
//!
//! **文档与路由同源**：所有业务路由通过 `utoipa_axum::routes!` 注册，
//! handler 上的 `#[utoipa::path]` 同时驱动真实路由与 `openapi.json` 生成，
//! 因此不存在"文档写了但路由没实现"的漂移（规格书 §2 / §11 验收第 3 条）。
//!
//! 中间件顺序说明：axum 的 `.layer()` **后调用者在外层**，
//! 因此代码顺序与请求经过顺序相反。这里按「请求经过顺序」的逆序书写：
//! 请求 → SetRequestId → PropagateRequestId → Trace → SecurityHeaders → CatchPanic
//! → Timeout → 初始化和认证门禁 → 时区处理 → handler。

use std::{any::Any, time::Duration};

use axum::{
    Router, extract::DefaultBodyLimit, http::HeaderName, middleware, response::IntoResponse,
    routing::get,
};
use tower_http::{
    catch_panic::CatchPanicLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};
use utoipa::openapi::{Info, OpenApiBuilder, OpenApiVersion, Tag};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::{handlers, middleware as app_middleware, state::AppState};

/// 请求 ID 头名称。
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// OpenAPI 文档标题。
const API_TITLE: &str = "Personal Blog Backend API";

/// 组装完整路由。
pub fn build(state: AppState) -> Router {
    let (router, openapi) = openapi_router().split_for_parts();
    let timeout = Duration::from_secs(state.config().http.request_timeout_secs);
    let body_limit = state.config().http.body_limit_bytes;

    let expose_openapi = !state.config().app.env.is_prod() || state.config().app.dev_mode;
    let openapi_handler = move || {
        let openapi = openapi.clone();
        async move {
            if expose_openapi {
                axum::Json(openapi).into_response()
            } else {
                crate::error::AppError::NotFound.into_response()
            }
        }
    };

    router
        .route("/openapi.json", get(openapi_handler))
        // 未匹配路由与不允许的方法都必须返回 Problem Details，不能是框架默认纯文本。
        .fallback(|| async { crate::error::AppError::NotFound.into_response() })
        .method_not_allowed_fallback(|| async {
            crate::error::AppError::MethodNotAllowed.into_response()
        })
        // 请求体大小限制
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::api::timezone::render,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            app_middleware::require_second_factor,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            app_middleware::browser_guard,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            app_middleware::rate_limit_auth,
        ))
        // 未初始化门禁：白名单以外的端点在站点未初始化时一律 503（规格书 §9.1）
        .layer(middleware::from_fn_with_state(
            state.clone(),
            handlers::setup::require_initialised,
        ))
        // 防 Exploit、扫描探测与 IP 黑名单门禁
        .layer(middleware::from_fn_with_state(
            state.config().http.clone(),
            app_middleware::exploit_guard,
        ))
        // 处理超时
        .layer(middleware::from_fn_with_state(
            timeout,
            app_middleware::timeout,
        ))
        // panic 不能打断整个进程，也不能把 panic 信息回显给客户端
        .layer(CatchPanicLayer::custom(handle_panic))
        .layer(middleware::from_fn(app_middleware::security_headers))
        .layer(middleware::from_fn(app_middleware::observe))
        .layer(TraceLayer::new_for_http().make_span_with(make_span))
        // 把请求 ID 回写到响应头
        .layer(PropagateRequestIdLayer::new(HeaderName::from_static(
            REQUEST_ID_HEADER,
        )))
        // 最外层：为每个请求生成/透传请求 ID
        .layer(SetRequestIdLayer::new(
            HeaderName::from_static(REQUEST_ID_HEADER),
            MakeRequestUuid,
        ))
        .with_state(state)
}

/// 业务路由 + OpenAPI 元数据。**新端点加在这里**，不要在别处手工注册。
///
/// 公开给 `examples/dump-openapi.rs` 使用：`openapi.json` 必须由**同一份**路由定义生成，
/// 不允许手工维护第二份（规格书 §11 验收第 3 条）。
pub fn openapi_router() -> OpenApiRouter<AppState> {
    let mut info = Info::new(API_TITLE, env!("CARGO_PKG_VERSION"));
    info.description = Some(
        "Personal blog backend. Authentication uses HttpOnly cookies plus a double-submit CSRF token \
         (see docs/API.md section 1.4). Errors follow RFC 9457 Problem Details. \
         List endpoints document their own paging parameters."
            .to_owned(),
    );

    // 标签分组：`ops` 是运维端点；业务端点后续按资源加 `auth` / `articles` / ...
    let mut ops_tag = Tag::new("ops");
    ops_tag.description =
        Some("Operational endpoints: liveness, readiness and robots policy".to_owned());

    let document = OpenApiBuilder::new()
        .openapi(OpenApiVersion::Version31)
        .info(info)
        .tags(Some([ops_tag]))
        .build();

    OpenApiRouter::with_openapi(document)
        // 运维端点
        .routes(routes!(handlers::health::healthz))
        .routes(routes!(handlers::health::readyz))
        .routes(routes!(handlers::health::robots_txt))
        .routes(routes!(handlers::feeds::rss))
        .routes(routes!(handlers::feeds::english_rss))
        .routes(routes!(handlers::feeds::sitemap))
        // 初始化引导
        .routes(routes!(handlers::setup::status))
        .routes(routes!(handlers::setup::complete))
        // 认证与会话
        .routes(routes!(handlers::auth::login))
        .routes(routes!(handlers::auth::refresh))
        .routes(routes!(handlers::auth::logout))
        .routes(routes!(handlers::auth::logout_all))
        // 当前用户与账号安全
        .routes(routes!(handlers::auth::me))
        .routes(routes!(handlers::account::register))
        .routes(routes!(handlers::account::setup_totp))
        .routes(routes!(handlers::account::enable_totp))
        .routes(routes!(handlers::account::disable_totp))
        .routes(routes!(handlers::account::challenge))
        .routes(routes!(handlers::account::send_email_code))
        .routes(routes!(handlers::account::verify_email))
        .routes(routes!(handlers::account::resend_verification))
        .routes(routes!(handlers::account::regenerate_codes))
        .routes(routes!(handlers::account::like_article))
        .routes(routes!(handlers::account::unlike_article))
        .routes(routes!(handlers::account::bookmark_article))
        .routes(routes!(handlers::account::unbookmark_article))
        .routes(routes!(handlers::account::my_bookmarks))
        // 内容
        .routes(routes!(handlers::content::list_articles))
        .routes(routes!(handlers::content::get_article))
        .routes(routes!(handlers::content::record_article_view))
        .routes(routes!(handlers::content::create_article))
        .routes(routes!(handlers::content::update_article))
        .routes(routes!(handlers::content::delete_article))
        .routes(routes!(handlers::content::update_article_status))
        .routes(routes!(handlers::content::list_pages))
        .routes(routes!(handlers::content::get_page))
        .routes(routes!(handlers::content::create_page))
        .routes(routes!(handlers::content::update_page))
        .routes(routes!(handlers::content::delete_page))
        .routes(routes!(handlers::content::list_categories))
        .routes(routes!(handlers::content::get_category))
        .routes(routes!(handlers::content::create_category))
        .routes(routes!(handlers::content::update_category))
        .routes(routes!(handlers::content::delete_category))
        .routes(routes!(handlers::content::list_article_comments))
        .routes(routes!(handlers::content::list_comments))
        .routes(routes!(handlers::content::create_comment))
        .routes(routes!(handlers::content::update_comment))
        .routes(routes!(handlers::content::delete_comment))
        // 站点与人
        .routes(routes!(handlers::admin::get_settings))
        .routes(routes!(handlers::admin::patch_settings))
        .routes(routes!(handlers::admin::list_alerts))
        .routes(routes!(handlers::admin::ack_alert))
        .routes(routes!(handlers::admin::list_audit))
        .routes(routes!(handlers::admin::list_media))
        .routes(routes!(handlers::admin::upload_media))
        .routes(routes!(handlers::admin::get_media))
        .routes(routes!(handlers::admin::delete_media))
        .routes(routes!(handlers::admin::list_users))
        .routes(routes!(handlers::admin::get_user))
        .routes(routes!(handlers::admin::patch_me))
        .routes(routes!(handlers::admin::patch_user))
        .routes(routes!(handlers::admin::change_password))
        .routes(routes!(handlers::admin::delete_user))
        .routes(routes!(handlers::admin::set_group))
        .routes(routes!(handlers::admin::set_permissions))
        .routes(routes!(handlers::admin::set_admin))
        .routes(routes!(handlers::admin::set_ban))
        .routes(routes!(handlers::admin::unban_user))
}

/// 构造带请求 ID 的 tracing span，保证日志可跨服务关联。
fn make_span(request: &axum::extract::Request) -> tracing::Span {
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("-");

    tracing::info_span!(
        "http_request",
        request_id = %request_id,
        method = %request.method(),
        path = %request.uri().path(),
    )
}

/// panic 统一转换为 500 Problem Details；panic 内容只进日志。
fn handle_panic(payload: Box<dyn Any + Send + 'static>) -> axum::response::Response {
    let detail = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic payload");

    tracing::error!(panic.payload = %detail, "request handler panicked; intercepted");

    crate::error::AppError::Internal(anyhow::anyhow!("request handler panicked")).into_response()
}
