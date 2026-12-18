//! 健康检查与运维端点：`/healthz`、`/readyz`、`/metrics`。
//!
//! 三者的职责严格区分（规格书 §5，DESIGN §10.7）：
//! - `/healthz`：**只**反映进程存活，绝不触碰外部依赖，避免依赖抖动导致编排系统重启全部实例；
//! - `/readyz`：探测 PostgreSQL 与 Valkey，失败时返回 503，让负载均衡把实例摘除；
//! - `/metrics`：Prometheus 文本格式，需要令牌或可信网络。
//!
//! 每个 handler 都带 `#[utoipa::path]`，且路由由 `utoipa_axum::routes!` 注册，
//! 因此 `openapi.json` 与真实路由**同源**，不会漂移。

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{
    api::{
        dto::{Dependencies, DependencyState, HealthData, ReadinessData},
        json,
        state::AppState,
    },
    deps,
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
    let db_result = deps::probe_db(state.db()).await;
    let valkey_result = deps::probe_valkey(&state.valkey()).await;

    record_dependency("postgresql", db_result.is_ok());
    record_dependency("valkey", valkey_result.is_ok());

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

/// `GET /metrics` —— Prometheus 文本指标。
///
/// 鉴权：配置了 `BLOG_METRICS_TOKEN` 时必须提供 `X-Metrics-Token` 头（常量时间比较）；
/// 未配置时视为「仅内网可访问」，生产环境会在配置校验阶段拒绝这种组合。
#[utoipa::path(
    get,
    path = "/metrics",
    tag = "ops",
    summary = "Prometheus metrics",
    description = "Prometheus text exposition format. When a metrics token is configured, the `X-Metrics-Token` header is required.",
    params(
        ("X-Metrics-Token" = Option<String>, Header, description = "Metrics access token")
    ),
    responses(
        (status = 200, description = "Metrics in Prometheus text format", content_type = "text/plain"),
        (status = 401, description = "Missing or invalid metrics token", body = crate::error::ProblemDetails)
    )
)]
pub async fn metrics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(expected) = &state.config().telemetry.metrics_token {
        let provided = headers
            .get("x-metrics-token")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();

        if !constant_time_eq(provided.as_bytes(), expected.expose().as_bytes()) {
            tracing::debug!(probe = "metrics", "metrics endpoint authentication failed");
            return crate::error::AppError::Unauthorized(
                "The metrics endpoint requires a valid X-Metrics-Token header".into(),
            )
            .into_response();
        }
    }

    let body = state.prometheus().render();
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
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

fn record_dependency(dependency: &'static str, up: bool) {
    metrics::gauge!("blog_dependency_up", "dependency" => dependency).set(if up {
        1.0
    } else {
        0.0
    });
}

/// 常量时间字节比较，避免通过响应时间侧信道推断令牌。
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_matches_equality() {
        assert!(constant_time_eq(b"token", b"token"));
        assert!(!constant_time_eq(b"token", b"toke"));
        assert!(!constant_time_eq(b"token", b"toker"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }
}
