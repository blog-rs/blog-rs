//! Private scrape service. It never shares the application's router or access policy.
use crate::{api::AppState, telemetry};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

/// Construct an independent router for the explicitly configured monitoring socket.
pub fn router(state: AppState, snapshot: watch::Receiver<String>) -> Router {
    Router::new()
        .route("/metrics", get(scrape))
        .with_state((state, snapshot))
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let mut custom = headers.get_all("x-metrics-token").iter();
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    let supplied = match (custom.next(), auth.next()) {
        (Some(value), None) if custom.next().is_none() => Some(value.as_bytes()),
        (None, Some(value)) if auth.next().is_none() => value.as_bytes().strip_prefix(b"Bearer "),
        _ => None,
    };
    supplied.is_some_and(|provided| {
        !provided.is_empty() && bool::from(provided.ct_eq(token.as_bytes()))
    })
}

async fn scrape(
    State((state, snapshot)): State<(AppState, watch::Receiver<String>)>,
    headers: HeaderMap,
) -> Response {
    if state
        .config()
        .telemetry
        .metrics_token
        .as_ref()
        .is_some_and(|token| !authorized(&headers, token.expose()))
    {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
        )
            .into_response();
    }
    telemetry::sample_pool(&state);
    let mut body = state.prometheus().render();
    body.push_str(&snapshot.borrow());
    (
        [
            (
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_one_credential_only() {
        let mut headers = HeaderMap::new();
        assert!(!authorized(&headers, "test"));
        headers.insert(header::AUTHORIZATION, "Bearer test".parse().unwrap());
        assert!(authorized(&headers, "test"));
        assert!(!authorized(&headers, "other"));
        headers.insert("x-metrics-token", "test".parse().unwrap());
        assert!(!authorized(&headers, "test"));
        headers.remove(header::AUTHORIZATION);
        assert!(authorized(&headers, "test"));
        headers.append("x-metrics-token", "test".parse().unwrap());
        assert!(!authorized(&headers, "test"));
    }
}
