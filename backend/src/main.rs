//! 进程入口。
//!
//! 只做四件事：解析启动参数 → 加载并校验配置 → 初始化遥测并连接依赖 → 启动 HTTP 服务。
//! 任何业务逻辑都不允许写在这里（规格书 §10）。

#![forbid(unsafe_code)]
// 单元测试允许 unwrap/expect/panic：测试代码断言失败就应该直接 panic。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    process::ExitCode,
    time::Duration,
};

mod server;
mod startup;
use blog_backend::{
    ExitCode as AppExitCode, api,
    auth::bootstrap::BootstrapTokenStore,
    eol::EolChecker,
    kv::{KvStore, RedisKv},
    repo::Repo,
    service::articles::ArticleService,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

/// 启动参数。
#[derive(Debug, Default, Clone, Copy)]
struct CliArgs {
    /// `--safe-mode`：EOL 相关检查 fail-closed。
    safe_mode: bool,
    /// `--dev`：开发模式（不依赖 `BLOG_DEV_MODE`）。
    dev_mode: bool,
    /// `--migrate`：启动时执行数据库迁移。
    migrate: bool,
    /// `--healthcheck`：以容器进程的监听地址探测 /healthz。
    healthcheck: bool,
}

fn main() -> ExitCode {
    // tokio 运行时必须在 main 之后手动构建，这样启动参数解析（可能失败退出）
    // 不需要先付出一个运行时的代价。
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            // 此刻日志子系统尚未初始化，只能用 stderr 报告致命错误。
            eprintln!("failed to create the tokio runtime: {error}");
            return exit_code(AppExitCode::DependencyUnavailable);
        }
    };

    let code = runtime.block_on(run());
    // Blocking jobs cannot be cancelled by dropping their async waiters.
    runtime.shutdown_background();
    code
}

async fn run() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS, // --help / --version 已输出
        Err(message) => {
            eprintln!("invalid startup arguments: {message}");
            eprintln!("{}", USAGE);
            return exit_code(AppExitCode::ConfigError);
        }
    };
    if args.healthcheck {
        return match tokio::time::timeout(Duration::from_secs(3), probe_health()).await {
            Ok(Ok(())) => ExitCode::SUCCESS,
            Ok(Err(error)) => {
                eprintln!("health check failed: {error}");
                ExitCode::FAILURE
            }
            Err(_) => {
                eprintln!("health check timed out");
                ExitCode::FAILURE
            }
        };
    }

    match start(args).await {
        Ok(code) => code,
        Err(error) => exit_code(error),
    }
}

async fn start(args: CliArgs) -> Result<ExitCode, AppExitCode> {
    let (config, telemetry) = startup::configure(args)?;
    let (db, valkey) = startup::connect(&config).await?;
    let kv: std::sync::Arc<dyn KvStore> = std::sync::Arc::new(RedisKv::new(valkey.clone()));
    let mut lifecycle = EolChecker::new(config.eol.clone());
    let snapshot = lifecycle.subscribe();
    let strict_lifecycle = config.app.safe_mode || !config.eol.strict_products.is_empty();
    if strict_lifecycle
        && lifecycle
            .check(&db, &valkey, kv.as_ref(), config.app.safe_mode)
            .await
    {
        return Err(AppExitCode::EolRejected);
    }

    // 初始化引导令牌：未完成初始化时它是唯一的入口凭证
    let bootstrap_store = std::sync::Arc::new(BootstrapTokenStore::new(
        config.bootstrap.token_file.clone(),
        Duration::from_secs(config.bootstrap.rotate_secs),
        config.bootstrap.log_token,
    ));
    let auth_service =
        startup::authentication(&config, db.clone(), kv.clone(), bootstrap_store.clone())?;
    let rotation = auth_service
        .start_bootstrap_rotation()
        .await
        .map_err(|error| {
            tracing::error!(%error, "could not determine bootstrap status");
            AppExitCode::DependencyUnavailable
        })?;
    if rotation.is_some() {
        tracing::info!(
            bootstrap.token_file = %config.bootstrap.token_file.display(),
            bootstrap.rotate_secs = config.bootstrap.rotate_secs,
            bootstrap.log_token = config.bootstrap.log_token,
            "bootstrap token rotation started"
        );
    }
    let lifecycle_db = db.clone();
    let lifecycle_valkey = valkey.clone();
    let lifecycle_period = Duration::from_secs(config.eol.recheck_interval_hours * 3600);
    let safe_mode = config.app.safe_mode;
    let lifecycle_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(lifecycle_period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        if strict_lifecycle {
            interval.tick().await;
        }
        loop {
            tokio::select! {
                biased;
                _ = interval.tick() => {
                    lifecycle.check(&lifecycle_db, &lifecycle_valkey, kv.as_ref(), safe_mode).await;
                }
                () = tokio::time::sleep(Duration::from_secs(60)), if lifecycle.delivery_pending() => {
                    lifecycle.retry_delivery().await;
                }
            }
        }
    });

    let scheduler_db = db.clone();
    let state = api::AppState::new(
        config.clone(),
        db,
        valkey,
        telemetry.prometheus().clone(),
        std::sync::Arc::clone(&bootstrap_store),
        auth_service,
    );

    let scheduler = tokio::spawn(schedule_publications(scheduler_db));
    let outcome = server::serve(state, &config, snapshot).await;
    if let Some(task) = rotation {
        task.abort();
    }
    scheduler.abort();
    lifecycle_task.abort();

    Ok(outcome)
}

async fn schedule_publications(scheduler_db: sqlx::PgPool) {
    let mut interval = tokio::time::interval(Duration::from_secs(30));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let service = ArticleService::new(Repo::new(scheduler_db.clone()));
        let result = service.publish_due().await;
        blog_backend::telemetry::job_completed("publish_due", result.is_ok());
        match result {
            Ok(ids) if !ids.is_empty() => {
                metrics::counter!("blog_scheduled_articles_published_total")
                    .increment(ids.len() as u64);
                tracing::info!(count = ids.len(), "published due articles");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::error!(error = %error, "scheduled publish failed");
            }
        }
        let purge = blog_backend::repo::idempotency::purge_expired(&scheduler_db).await;
        blog_backend::telemetry::job_completed("purge_idempotency", purge.is_ok());
        if let Err(error) = purge {
            tracing::error!(%error, "could not remove expired idempotency records");
        }
    }
}

async fn probe_health() -> anyhow::Result<()> {
    let address = std::env::var("BLOG_HTTP_BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let mut address: SocketAddr = address.parse()?;
    if address.ip().is_unspecified() {
        let loopback = if address.is_ipv4() {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        } else {
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        };
        address.set_ip(loopback);
    }
    let mut stream = TcpStream::connect(address).await?;
    let request = format!("GET /healthz HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut status = [0; b"HTTP/1.1 200 ".len()];
    stream.read_exact(&mut status).await?;
    anyhow::ensure!(&status == b"HTTP/1.1 200 ", "unexpected HTTP status");
    Ok(())
}

const USAGE: &str = "\
Usage: blog-backend [options]

Options:
  --safe-mode   Fail closed on EOL checks at startup (refuses to start on an EOL or unknown
                dependency version, or when the EOL API is unreachable; exit code 3)
  --dev         Dev mode (relaxes cookie Secure attribute and browser origin checks)
  --migrate     Run database migrations at startup (default: off; prefer a dedicated job)
  --healthcheck Probe the running process at /healthz (exit code 1 if unhealthy)
  -h, --help    Print this help
  -V, --version Print the version

Exit codes:
  0 success   2 configuration error   3 refused to start due to EOL   4 dependency unreachable
";

fn parse_args<I>(args: I) -> Result<Option<CliArgs>, String>
where
    I: IntoIterator<Item = String>,
{
    let mut parsed = CliArgs::default();

    for arg in args {
        match arg.as_str() {
            "--safe-mode" => parsed.safe_mode = true,
            "--dev" => parsed.dev_mode = true,
            "--migrate" => parsed.migrate = true,
            "--healthcheck" => parsed.healthcheck = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("blog-backend {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    Ok(Some(parsed))
}

fn exit_code(code: AppExitCode) -> ExitCode {
    // 退出码都是小的正数，转换不会失败。
    ExitCode::from(u8::try_from(code.as_i32()).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_stops_waiting_for_stalled_requests() {
        let (started, shutdown) = tokio::sync::oneshot::channel();
        started.send(()).unwrap();
        assert!(
            server::drain_http(std::future::pending(), shutdown, Duration::ZERO)
                .await
                .is_none()
        );
    }

    #[test]
    fn parses_known_flags() {
        let parsed = parse_args(["--safe-mode", "--migrate", "--healthcheck"].map(str::to_owned))
            .unwrap()
            .unwrap();
        assert!(parsed.safe_mode);
        assert!(parsed.migrate);
        assert!(parsed.healthcheck);
        assert!(!parsed.dev_mode);
    }

    #[test]
    fn rejects_unknown_flags() {
        assert!(parse_args(["--nope".to_owned()]).is_err());
    }

    #[test]
    fn help_short_circuits() {
        assert!(parse_args(["--help".to_owned()]).unwrap().is_none());
    }

    #[test]
    fn exit_codes_follow_documented_values() {
        assert_eq!(exit_code(AppExitCode::ConfigError), ExitCode::from(2u8));
        assert_eq!(exit_code(AppExitCode::EolRejected), ExitCode::from(3u8));
        assert_eq!(
            exit_code(AppExitCode::DependencyUnavailable),
            ExitCode::from(4u8)
        );
    }
}
