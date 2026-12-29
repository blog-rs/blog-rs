//! A separate, opt-in Pingora service. Scrapes never pass through the public proxy.
use async_trait::async_trait;
use http::{Method, Response, StatusCode, header};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use pingora::{
    apps::http_app::ServeHttp,
    protocols::http::ServerSession,
    server::{Server, ShutdownWatch},
    services::{
        background::{BackgroundService, background_service},
        listening::Service,
    },
};
use std::{
    env,
    net::SocketAddr,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub struct Traffic {
    started: Instant,
    pub route: &'static str,
}

impl Traffic {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            route: "other",
        }
    }

    pub fn record(&self, status: Option<StatusCode>) {
        let status = status.map_or_else(|| "aborted".to_owned(), |s| s.as_str().to_owned());
        metrics::counter!("blog_gateway_requests_total", "route" => self.route, "status" => status)
            .increment(1);
        metrics::histogram!("blog_gateway_request_duration_seconds","route" => self.route)
            .record(self.started.elapsed());
    }
}

pub fn route(path: &str) -> &'static str {
    if path.starts_with("/api/v1/") {
        "api"
    } else if crate::routes::is_upstream(path) {
        "feed"
    } else if path.starts_with("/admin/") || path == "/admin" {
        "admin"
    } else if crate::routes::public_shell(path).is_some() {
        "page"
    } else {
        "static"
    }
}

pub fn denied(reason: &'static str, status: StatusCode) -> Option<StatusCode> {
    metrics::counter!("blog_gateway_rejections_total", "reason" => reason).increment(1);
    Some(status)
}

struct Upkeep(PrometheusHandle);

#[async_trait]
impl BackgroundService for Upkeep {
    async fn start(&self, mut shutdown: ShutdownWatch) {
        while tokio::time::timeout(Duration::from_secs(10), shutdown.changed())
            .await
            .is_err()
        {
            self.0.run_upkeep();
        }
    }
}

struct Scrape {
    recorder: PrometheusHandle,
    token: String,
}

#[async_trait]
impl ServeHttp for Scrape {
    async fn response(&self, session: &mut ServerSession) -> Response<Vec<u8>> {
        let request = session.req_header();
        let mut values = request.headers.get_all(header::AUTHORIZATION).iter();
        let authorized = values
            .next()
            .and_then(|v| v.as_bytes().strip_prefix(b"Bearer "))
            .is_some_and(|v| bool::from(v.ct_eq(self.token.as_bytes())))
            && values.next().is_none();
        let (status, body) = if request.uri.path() != "/metrics" {
            (StatusCode::NOT_FOUND, Vec::new())
        } else if request.method != Method::GET {
            (StatusCode::METHOD_NOT_ALLOWED, Vec::new())
        } else if !authorized {
            (StatusCode::UNAUTHORIZED, Vec::new())
        } else {
            (StatusCode::OK, self.recorder.render().into_bytes())
        };
        let mut resp = Response::new(body);
        *resp.status_mut() = status;
        let length = resp.body().len();
        let headers = resp.headers_mut();
        headers.insert(header::CONTENT_LENGTH, length.into());
        headers.insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
        headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
        );
        resp
    }
}

pub fn install(server: &mut Server, public: SocketAddr) -> Result<(), Box<dyn std::error::Error>> {
    let raw = env::var("BLOG_GATEWAY_METRICS_BIND").unwrap_or_default();
    if raw.trim().is_empty() {
        return Ok(());
    }
    let bind = raw.parse::<SocketAddr>()?;
    if bind.port() == public.port() || bind.port() == 0 {
        return Err("BLOG_GATEWAY_METRICS_BIND requires a dedicated port".into());
    }
    let token = env::var("BLOG_METRICS_TOKEN").unwrap_or_default();
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("BLOG_GATEWAY_METRICS_BIND requires BLOG_METRICS_TOKEN".into());
    }
    let recorder = PrometheusBuilder::new()
        .set_buckets(&[
            0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
        ])?
        .install_recorder()?;
    metrics::describe_counter!(
        "blog_gateway_requests_total",
        "Public gateway requests by route group and final status"
    );
    metrics::describe_counter!("blog_gateway_rejections_total", "Denials by gateway policy");
    metrics::describe_histogram!(
        "blog_gateway_request_duration_seconds",
        "Gateway request duration including response transfer"
    );
    metrics::describe_gauge!("blog_gateway_build_info", "Running gateway version");
    metrics::gauge!("blog_gateway_build_info","version" => env!("CARGO_PKG_VERSION")).set(1.0);
    for reason in [
        "blocked_ip",
        "ci_rate_limit",
        "rate_limit",
        "ci_invalid",
        "hotlink",
        "crawler",
        "exploit",
    ] {
        metrics::counter!("blog_gateway_rejections_total", "reason" => reason).absolute(0);
    }
    server.add_service(background_service(
        "metrics upkeep",
        Upkeep(recorder.clone()),
    ));
    let mut service = Service::new("private metrics".into(), Scrape { recorder, token });
    service.threads = Some(1);
    service.add_tcp(&bind.to_string());
    server.add_service(service);
    Ok(())
}
