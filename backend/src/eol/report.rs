//! A complete site-level batch is replaced atomically, including successful checks.
//! No per-process HTTP metrics or credentials are ever sent to the Pushgateway.
use super::{Body, Client, EolConfig, HttpsConnectorBuilder, TokioExecutor, Verdict};
use axum::http::{Request, header};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use metrics_exporter_prometheus::PrometheusBuilder;
use std::time::Duration;

pub(super) struct Check {
    pub product: &'static str,
    pub verdict: Verdict,
    pub eol: Option<Date>,
    pub refuses_startup: bool,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Approaching => "approaching",
            Self::SupportEnded => "support_ended",
            Self::Ended => "ended",
            Self::Unknown => "unknown",
            Self::Unavailable => "unavailable",
        }
    }
}

pub(super) fn render(checks: &[Check], interval_hours: u64) -> String {
    // A new registry per batch drops old verdict labels, including Valkey ↔ Redis switches.
    let recorder = PrometheusBuilder::new().build_recorder();
    metrics::with_local_recorder(&recorder, || {
        metrics::describe_gauge!(
            "blog_dependency_eol_timestamp_seconds",
            "Unix time at 00:00 UTC on the final maintenance date, NaN if no date is available"
        );
        metrics::describe_gauge!(
            "blog_dependency_eol_status",
            "Current lifecycle verdict for each checked product"
        );
        metrics::describe_gauge!(
            "blog_dependency_eol_strict_failure",
            "Whether this result would prevent a strict startup under the configured policy"
        );
        metrics::describe_gauge!(
            "blog_eol_last_check_timestamp_seconds",
            "Unix time of the last completed lifecycle check"
        );
        metrics::describe_gauge!(
            "blog_eol_check_interval_seconds",
            "Configured time between lifecycle checks"
        );
        metrics::gauge!("blog_eol_last_check_timestamp_seconds")
            .set(Timestamp::now().as_second() as f64);
        metrics::gauge!("blog_eol_check_interval_seconds").set((interval_hours * 3600) as f64);
        for check in checks {
            let timestamp = check
                .eol
                .and_then(|date| TimeZone::UTC.to_timestamp(date.at(0, 0, 0, 0)).ok());
            metrics::gauge!("blog_dependency_eol_timestamp_seconds", "product" => check.product)
                .set(timestamp.map_or(f64::NAN, |time| time.as_second() as f64));
            metrics::gauge!("blog_dependency_eol_status", "product" => check.product,
                "verdict" => check.verdict.label())
            .set(1.0);
            metrics::gauge!("blog_dependency_eol_strict_failure", "product" => check.product)
                .set(f64::from(check.refuses_startup));
        }
    });
    recorder.handle().render()
}

pub(super) async fn push(config: &EolConfig, snapshot: &str) -> bool {
    let Some(origin) = &config.pushgateway_url else {
        return true;
    };
    let target = format!(
        "{}/metrics/job/blog-eol/blog_site/{}",
        origin.trim_end_matches('/'),
        config.monitoring_site
    );
    // Bound even a failing safe-mode startup. Never follow redirects or log headers/bodies.
    let result = tokio::time::timeout(Duration::from_secs(4), async {
        let first = send(config, &target, snapshot).await;
        if first.is_ok() {
            return first;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        send(config, &target, snapshot).await
    })
    .await;
    let ok = matches!(result, Ok(Ok(())));
    metrics::gauge!("blog_eol_push_success").set(f64::from(ok));
    if !ok {
        metrics::counter!("blog_eol_push_failures_total").increment(1);
        tracing::error!(
            "EOL Pushgateway delivery failed or timed out; check connectivity and credentials"
        );
    }
    ok
}

async fn send(config: &EolConfig, target: &str, body: &str) -> anyhow::Result<()> {
    // Keep the lifecycle source HTTPS-only. Plain HTTP here is for isolated internal services.
    let connector = HttpsConnectorBuilder::new()
        .with_webpki_roots()
        .https_or_http()
        .enable_http1()
        .build();
    let client = Client::builder(TokioExecutor::new()).build(connector);
    let mut builder = Request::put(target).header(
        header::CONTENT_TYPE,
        "text/plain; version=0.0.4; charset=utf-8",
    );
    if let Some(token) = &config.pushgateway_token {
        let mut value = header::HeaderValue::from_str(&format!("Bearer {}", token.expose()))?;
        value.set_sensitive(true);
        builder = builder.header(header::AUTHORIZATION, value);
    }
    let response = client
        .request(builder.body(Body::from(body.to_owned()))?)
        .await?;
    anyhow::ensure!(response.status().is_success(), "push rejected");
    Ok(())
}
