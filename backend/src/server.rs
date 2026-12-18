//! HTTP listener lifecycle and bounded graceful shutdown.
use super::exit_code;
use blog_backend::{ExitCode as AppExitCode, api, config::Config};
use std::{
    future::{Future, IntoFuture},
    net::SocketAddr,
    process::ExitCode,
    time::Duration,
};
use tokio::net::TcpListener;

pub(super) async fn serve(state: api::AppState, config: &Config) -> ExitCode {
    let router = api::router::build(state);

    let listener = match TcpListener::bind(config.http.bind).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(bind = %config.http.bind, error = %error, "failed to bind the listening socket");
            return exit_code(AppExitCode::DependencyUnavailable);
        }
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
    // 必须用 `into_make_service_with_connect_info`：handler 里的 `ConnectInfo<SocketAddr>`
    // 依赖这个扩展，否则会在运行时报 "Missing request extension" 并返回 500。
    // 这个坑编译期发现不了——只有真正发一个请求才会炸。
    let server = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = shutdown_started.send(());
    });

    let outcome = drain_http(server.into_future(), shutdown_received, shutdown_timeout).await;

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
    for (name, path) in [
        ("liveness", "/healthz"),
        ("readiness", "/readyz"),
        ("metrics", "/metrics"),
    ] {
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
