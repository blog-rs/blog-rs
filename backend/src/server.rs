//! HTTP listener lifecycle and bounded graceful shutdown.
use super::exit_code;
use blog_backend::{ExitCode as AppExitCode, api, config::Config};
use std::{future::Future, net::SocketAddr, process::ExitCode, time::Duration};
use tokio::net::TcpListener;

pub(super) async fn serve(
    state: api::AppState,
    config: &Config,
    snapshot: tokio::sync::watch::Receiver<String>,
) -> ExitCode {
    let router = api::router::build(state.clone());

    let listener = match bind_listener(config.http.bind).await {
        Ok(listener) => listener,
        Err(code) => return code,
    };
    let metrics = match config.telemetry.metrics_bind {
        Some(bind) => match bind_listener(bind).await {
            Ok(listener) => {
                tracing::info!(%bind, "private metrics listener started");
                Some(listener)
            }
            Err(code) => return code,
        },
        None => None,
    };
    let local_addr = listener.local_addr().unwrap_or(config.http.bind);
    tracing::info!(
        http.bind = %local_addr,
        http.shutdown_timeout_secs = config.http.shutdown_timeout_secs,
        "HTTP server started"
    );
    log_listening_endpoints(local_addr);

    let shutdown_timeout = Duration::from_secs(config.http.shutdown_timeout_secs);
    let (shutdown_started, shutdown_received) = tokio::sync::oneshot::channel();
    let (closing, closed) = tokio::sync::watch::channel(false);
    let server = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = closing.send(true);
        let _ = shutdown_started.send(());
    });
    let scrape = serve_metrics(metrics, state, snapshot, closed);
    let combined = async {
        tokio::try_join!(async { server.await }, scrape)?;
        Ok(())
    };
    let outcome = drain_http(combined, shutdown_received, shutdown_timeout).await;

    match outcome {
        Some(Ok(())) => tracing::info!("HTTP server shut down gracefully"),
        Some(Err(error)) => {
            tracing::error!(%error, "HTTP server terminated unexpectedly");
            return exit_code(AppExitCode::DependencyUnavailable);
        }
        None => tracing::warn!(
            timeout_secs = shutdown_timeout.as_secs(),
            "HTTP shutdown deadline reached; closing remaining connections"
        ),
    }
    ExitCode::SUCCESS
}

async fn bind_listener(addr: SocketAddr) -> Result<TcpListener, ExitCode> {
    TcpListener::bind(addr).await.map_err(|error| {
        tracing::error!(%addr, %error, "could not bind listening socket");
        exit_code(AppExitCode::DependencyUnavailable)
    })
}

async fn serve_metrics(
    listener: Option<TcpListener>,
    state: api::AppState,
    snapshot: tokio::sync::watch::Receiver<String>,
    mut closed: tokio::sync::watch::Receiver<bool>,
) -> std::io::Result<()> {
    let Some(listener) = listener else {
        return Ok(());
    };
    let router = api::handlers::metrics::router(state.clone(), snapshot);
    let monitor = blog_backend::telemetry::monitor(state);
    let serve = axum::serve(listener, router).with_graceful_shutdown(async move {
        let _ = closed.changed().await;
    });
    tokio::select! {
        result = async { serve.await } => result,
        () = monitor => Err(std::io::Error::other("dependency monitor stopped")),
    }
}

pub(super) async fn drain_http(
    server: impl Future<Output = std::io::Result<()>>,
    shutdown: tokio::sync::oneshot::Receiver<()>,
    timeout: Duration,
) -> Option<std::io::Result<()>> {
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => Some(result),
        Ok(()) = shutdown => tokio::time::timeout(timeout, server).await.ok(),
    }
}

fn log_listening_endpoints(addr: SocketAddr) {
    let scheme = "http";
    for (name, path) in [("liveness", "/healthz"), ("readiness", "/readyz")] {
        tracing::info!(probe = name, url = %format!("{scheme}://{addr}{path}"), "operational endpoints ready");
    }
}

/// 等待 `SIGTERM` / `SIGINT`，触发优雅停机（drain 在途请求）。
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %error, "failed to install the Ctrl+C handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(error) => {
                tracing::error!(error = %error, "failed to install the SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!(signal = "SIGINT", "shutdown signal received"),
        () = terminate => tracing::info!(signal = "SIGTERM", "shutdown signal received"),
    }
}
