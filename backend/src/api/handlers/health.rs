//! Health probes for the application port. Scrapes have a separate listener.

use axum::{
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{
    api::{
        dto::{Dependencies, DependencyState, HealthData, ReadinessData},
        json,
        state::AppState,
    },
    telemetry,
};

/// `GET /healthz` —— 存活探针。
///
/// 不查询任何外部依赖，永远返回 200。
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "ops",
    summary = "Liveness probe",
    description = "Reports process liveness only. Never touches PostgreSQL or Valkey, so dependency flapping cannot cause a cluster-wide restart. Always returns 200.",
    responses(
        (status = 200, description = "Process is alive", body = json::ApiResponse<HealthData>)
    )
)]
pub async fn healthz() -> Response {
    json::ok(HealthData { status: "ok" }).into_response()
}

/// `GET /readyz` —— 就绪探针。
///
/// 任一依赖不可用时返回 `503`，让负载均衡摘除本实例。
/// 失败原因（可能含连接串片段）只写日志，不回显给客户端。
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "ops",
    summary = "Readiness probe",
    description = "Probes PostgreSQL and Valkey. Returns 200 when both are reachable, 503 otherwise so the load balancer can drain this instance.",
    responses(
        (status = 200, description = "All dependencies are ready", body = json::ApiResponse<ReadinessData>),
        (status = 503, description = "At least one dependency is unavailable", body = crate::error::ProblemDetails)
    )
)]
pub async fn readyz(State(state): State<AppState>) -> Response {
    let (db_result, valkey_result) = telemetry::dependencies(&state).await;

    let dependencies = Dependencies {
        postgresql: DependencyState::from_up(db_result.is_ok()),
        valkey: DependencyState::from_up(valkey_result.is_ok()),
    };

    if db_result.is_ok() && valkey_result.is_ok() {
        return json::ok(ReadinessData {
            status: "ready",
            dependencies,
            uptime_secs: state.uptime_secs(),
        })
        .into_response();
    }

    for reason in [db_result.as_ref().err(), valkey_result.as_ref().err()]
        .into_iter()
        .flatten()
    {
        tracing::error!(probe = "readyz", reason = %reason, "dependency unavailable");
    }

    // 503 体沿用 Problem Details，并额外带上 dependencies 便于运维定位。
    let body = json::raw(serde_json::json!({
        "type": "https://blog-backend.local/problems/not-ready",
        "title": "Service Unavailable",
        "status": 503,
        "detail": "The service is temporarily unavailable: dependency probe failed",
        "dependencies": dependencies,
    }));

    let mut response = body.into_response();
    *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/problem+json"),
    );
    response
}

/// `GET /robots.txt` —— 后端防收录声明。
///
/// 后端服务仅通过同源网关对内提供 API，不应被任何搜索引擎直接抓取或索引。
#[utoipa::path(
    get,
    path = "/robots.txt",
    tag = "ops",
    summary = "Disallow all crawlers on the backend",
    description = "Explicitly instructs search engine crawlers not to index any backend endpoint.",
    responses(
        (status = 200, description = "Disallow-all robots.txt", content_type = "text/plain")
    )
)]
pub async fn robots_txt() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        "User-agent: *\nDisallow: /\n",
    )
        .into_response()
}
