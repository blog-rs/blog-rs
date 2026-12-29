//! 可观测性：结构化日志（JSON）、请求 ID、Prometheus 指标。
//!
//! 规格书 §10 禁止 `println!` 打日志；本模块是唯一的日志初始化入口。
//! 例外：bootstrap token 按 §9.3 要求必须**额外**打印到 stdout，那是一次性的机器可读输出，
//! 不是日志，因此单独实现（见后续 `bootstrap` 模块）。

mod runtime;
use metrics_exporter_prometheus::PrometheusHandle;
pub(crate) use runtime::{dependencies, sample_pool};
pub use runtime::{job_completed, monitor};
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

    let builder = metrics_exporter_prometheus::PrometheusBuilder::new();
    if config.metrics_bind.is_none() {
        // Avoid collecting buffered HTTP histograms when the listener is disabled.
        return Ok(Telemetry {
            prometheus: builder.build_recorder().handle(),
        });
    }
    let prometheus = builder
        .set_buckets(&[
            0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
        ])?
        .install_recorder()
        .map_err(|e| anyhow::anyhow!("failed to install the Prometheus recorder: {e}"))?;

    register_metric_metadata();
    initialize_series();
    Ok(Telemetry { prometheus })
}

fn initialize_series() {
    metrics::gauge!("blog_process_start_time_seconds")
        .set(jiff::Timestamp::now().as_second() as f64);
    metrics::gauge!("blog_build_info", "version" => env!("CARGO_PKG_VERSION")).set(1.0);
    metrics::counter!("blog_audit_write_failures_total").absolute(0);
    metrics::counter!("blog_eol_push_failures_total").absolute(0);
    metrics::gauge!("blog_http_requests_in_flight").set(0.0);
    // Give rate queries a zero baseline even on a newly bootstrapped site.
    metrics::counter!("blog_media_referer_missing_total").absolute(0);
    metrics::counter!("blog_permission_denials_total", "permission" => "admin").absolute(0);
    for reason in [
        "method",
        "uri_length",
        "malformed_path",
        "probe",
        "crawler",
        "origin",
        "hotlink",
        "ci_invalid",
    ] {
        metrics::counter!("blog_security_rejections_total", "reason" => reason).absolute(0);
    }
    for stage in ["login", "second_factor", "refresh"] {
        metrics::counter!("blog_auth_failures_total", "stage" => stage).absolute(0);
    }
    for bucket in [
        "ci-read",
        "ci-invalid",
        "api-public-read",
        "api-write",
        "article-view",
        "media",
    ] {
        metrics::counter!("blog_rate_limit_rejections_total", "bucket" => bucket).absolute(0);
    }
    metrics::counter!("blog_scheduled_articles_published_total").absolute(0);
    for task in ["publish_due", "purge_idempotency"] {
        metrics::gauge!("blog_background_last_success_timestamp_seconds", "task" => task).set(0.0);
        metrics::counter!("blog_background_runs_total", "task" => task, "result" => "error")
            .absolute(0);
    }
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
        "blog_http_requests_in_flight",
        "HTTP requests before response headers, excluding probes"
    );
    metrics::describe_gauge!(
        "blog_dependency_probe_duration_seconds",
        "Most recent dependency probe duration in seconds"
    );
    metrics::describe_gauge!("blog_db_pool_connections", "PostgreSQL pool size by state");
    metrics::describe_gauge!(
        "blog_db_pool_max_connections",
        "Maximum PostgreSQL pool size"
    );
    metrics::describe_gauge!(
        "blog_process_start_time_seconds",
        "Unix timestamp of process startup"
    );
    metrics::describe_gauge!("blog_build_info", "Running backend version");
    metrics::describe_gauge!(
        "blog_background_last_success_timestamp_seconds",
        "Last successful completion time by task, zero before first success"
    );
    metrics::describe_counter!(
        "blog_background_runs_total",
        "Completed background tasks by outcome"
    );
    metrics::describe_counter!(
        "blog_scheduled_articles_published_total",
        "Articles published by the scheduler"
    );
    metrics::describe_counter!(
        "blog_eol_checks_total",
        "Completed dependency checks by product and data source"
    );
    metrics::describe_gauge!(
        "blog_eol_push_success",
        "Outcome of the latest configured EOL push"
    );
    metrics::describe_counter!(
        "blog_eol_push_failures_total",
        "Failed EOL deliveries after retries"
    );
    metrics::describe_counter!(
        "blog_rate_limit_rejections_total",
        "HTTP middleware rate limit denials by quota"
    );
    metrics::describe_counter!(
        "blog_security_rejections_total",
        "Requests rejected by the HTTP security guards"
    );
    metrics::describe_counter!(
        "blog_auth_failures_total",
        "Unauthorized responses to login, second-factor and refresh requests"
    );
    metrics::describe_counter!(
        "blog_permission_denials_total",
        "Permission denials, labelled by permission"
    );
    metrics::describe_counter!(
        "blog_audit_write_failures_total",
        "Failed audit appends and failed acquisitions for standalone audit writes"
    );
    metrics::describe_counter!(
        "blog_media_referer_missing_total",
        "Media requests without a Referer header (anti-hotlink allow counter)"
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_idle_site_exposes_baselines_for_security_rates() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        metrics::with_local_recorder(&recorder, super::initialize_series);
        let body = recorder.handle().render();
        for sample in [
            r#"blog_security_rejections_total{reason="ci_invalid"} 0"#,
            r#"blog_permission_denials_total{permission="admin"} 0"#,
            r#"blog_rate_limit_rejections_total{bucket="ci-read"} 0"#,
            "blog_media_referer_missing_total 0",
        ] {
            assert!(body.contains(sample), "missing {sample}");
        }
        assert!(!body.contains("blog_eol_push_success"));
    }
}
