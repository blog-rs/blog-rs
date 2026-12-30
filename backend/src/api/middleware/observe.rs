//! Count outcomes outside the timeout and panic handlers, including early denials.
use axum::{
    extract::{MatchedPath, Request},
    http::{Method, StatusCode},
    middleware::Next,
    response::Response,
};
use std::time::Instant;

struct InFlight(metrics::Gauge);

impl Drop for InFlight {
    fn drop(&mut self) {
        // Also runs on cancellation (e.g. the client closed its socket).
        self.0.decrement(1.0);
    }
}

fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        Method::OPTIONS => "OPTIONS",
        _ => "OTHER",
    }
}

fn auth_outcome(method: &str, route: &str, status: StatusCode) {
    let stage = match (method, route) {
        ("POST", "/api/v1/auth/sessions") => "login",
        ("POST", "/api/v1/auth/2fa/challenges") => "second_factor",
        ("PUT", "/api/v1/auth/sessions/current") => "refresh",
        _ => return,
    };
    if status == StatusCode::UNAUTHORIZED {
        metrics::counter!("blog_auth_failures_total", "stage" => stage).increment(1);
    }
}

pub(crate) async fn observe(request: Request, next: Next) -> Response {
    let matched = request.extensions().get::<MatchedPath>().cloned();
    let route = matched.as_ref().map_or("unmatched", MatchedPath::as_str);
    if matches!(route, "/healthz" | "/readyz") {
        return next.run(request).await;
    }
    let method = method_label(request.method());
    let active = InFlight(metrics::gauge!("blog_http_requests_in_flight"));
    active.0.increment(1.0);
    let started = Instant::now();
    let response = next.run(request).await;
    let status = response.status();
    metrics::histogram!("blog_http_request_duration_seconds", "route" => route.to_owned())
        .record(started.elapsed());
    metrics::counter!("blog_http_requests_total", "route" => route.to_owned(),
        "method" => method, "status" => status.as_str().to_owned())
    .increment(1);
    auth_outcome(method, route, status);
    response
}
