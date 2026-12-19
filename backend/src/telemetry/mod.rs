//! 可观测性：结构化日志（JSON）、请求 ID、Prometheus 指标。
//!
//! 规格书 §10 禁止 `println!` 打日志；本模块是唯一的日志初始化入口。
//! 例外：bootstrap token 按 §9.3 要求必须**额外**打印到 stdout，那是一次性的机器可读输出，
//! 不是日志，因此单独实现（见后续 `bootstrap` 模块）。

use metrics_exporter_prometheus::PrometheusHandle;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

use crate::config::{LogFormat, TelemetryConfig};

/// 初始化完成后的可观测性句柄。
#[derive(Clone)]
pub struct Telemetry {
    prometheus: PrometheusHandle,
}

impl Telemetry {
    /// Prometheus 指标句柄（用于 `/metrics` 渲染）。
    #[must_use]
    pub fn prometheus(&self) -> &PrometheusHandle {
        &self.prometheus
    }
}

impl std::fmt::Debug for Telemetry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Telemetry").finish_non_exhaustive()
    }
}

/// 初始化 `tracing` 与 `metrics`。
///
/// # Errors
/// - 日志过滤器非法；
/// - 全局 subscriber/recorder 已被初始化（重复初始化属于编程错误）。
pub fn init(config: &TelemetryConfig) -> anyhow::Result<Telemetry> {
    let filter = EnvFilter::try_new(&config.log_filter).map_err(|e| {
        anyhow::anyhow!("invalid log filter directive `{}`: {e}", config.log_filter)
    })?;

    match config.log_format {
        LogFormat::Json => {
            let layer = tracing_subscriber::fmt::layer()
                .json()
                .with_current_span(true)
                .with_span_list(false)
                .with_target(true);
            tracing_subscriber::registry()
                .with(filter)
                .with(layer)
                .try_init()?;
        }
        LogFormat::Pretty => {
            let layer = tracing_subscriber::fmt::layer().with_target(true);
            tracing_subscriber::registry()
                .with(filter)
                .with(layer)
                .try_init()?;
        }
    }

    let prometheus = metrics_exporter_prometheus::PrometheusBuilder::new()
        .install_recorder()
        .map_err(|e| anyhow::anyhow!("failed to install the Prometheus recorder: {e}"))?;

    register_metric_metadata();

    Ok(Telemetry { prometheus })
}

/// 注册指标元数据（HELP/TYPE），让 `/metrics` 输出自带说明。
fn register_metric_metadata() {
    metrics::describe_counter!(
        "blog_http_requests_total",
        "Total HTTP requests, labelled by method, route template and status code"
    );
    metrics::describe_histogram!(
        "blog_http_request_duration_seconds",
        "HTTP request handling duration in seconds"
    );
    metrics::describe_gauge!(
        "blog_dependency_up",
        "Dependency availability (1=up, 0=down); label: dependency"
    );
    metrics::describe_gauge!(
        "blog_dependency_eol_days_remaining",
        "Days remaining until the dependency version reaches EOL (negative means already EOL)"
    );
    metrics::describe_counter!(
        "blog_auth_failures_total",
        "Authentication failures, labelled by reason and dimension"
    );
    metrics::describe_counter!(
        "blog_permission_denials_total",
        "Permission denials, labelled by permission"
    );
    metrics::describe_counter!(
        "blog_audit_write_failures_total",
        "Audit log write failures (each one rolls back the business transaction)"
    );
    metrics::describe_counter!(
        "blog_media_referer_missing_total",
        "Media requests without a Referer header (anti-hotlink allow counter)"
    );
}
