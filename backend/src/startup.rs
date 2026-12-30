//! Configuration, dependency checks and authentication wiring.
use super::CliArgs;
use blog_backend::{
    ExitCode as AppExitCode,
    auth::{
        bootstrap::BootstrapTokenStore, password, session::RefreshTokenStore, token::TokenIssuer,
    },
    config::Config,
    deps,
    kv::KvStore,
    repo::Repo,
    service::auth::AuthService,
    telemetry,
};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};

pub(super) fn configure(args: CliArgs) -> Result<(Config, telemetry::Telemetry), AppExitCode> {
    // .env 仅用于本地开发；缺失不算错误，内容永不打印。
    let _ = dotenvy::dotenv();

    let mut config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("configuration error: {error}");
            return Err(AppExitCode::ConfigError);
        }
    };

    // 命令行开关覆盖环境变量。
    config.app.safe_mode = args.safe_mode;
    config.app.dev_mode |= args.dev_mode;
    config.database.migrate_on_start |= args.migrate;

    if let Err(error) = config.validate() {
        eprintln!("configuration error: {error}");
        return Err(AppExitCode::ConfigError);
    }

    let telemetry = match telemetry::init(&config.telemetry) {
        Ok(telemetry) => telemetry,
        Err(error) => {
            eprintln!("failed to initialise telemetry: {error}");
            return Err(AppExitCode::ConfigError);
        }
    };

    metrics::describe_gauge!(
        "blog_dev_mode_enabled",
        "Whether development mode is active in this environment"
    );
    metrics::gauge!("blog_dev_mode_enabled", "environment" => config.app.env.to_string())
        .set(f64::from(config.app.dev_mode));

    tracing::info!(
        app.version = env!("CARGO_PKG_VERSION"),
        config = %config.redacted(),
        "startup configuration loaded (secrets redacted)"
    );

    // dev 模式在生产环境属于高危配置：虽已在 validate() 中要求显式放行，仍需醒目告警。
    if config.app.env.is_prod() && config.app.dev_mode {
        tracing::warn!(
            security.exposure = "dev_mode_in_prod",
            "running in dev mode in a production environment: origin checks are relaxed, use only on trusted networks"
        );
    }

    tracing::info!(
        eol.allow_stale_cache = config.eol.allow_stale_cache,
        eol.safe_mode = config.app.safe_mode,
        "EOL check switches"
    );

    Ok((config, telemetry))
}

pub(super) async fn connect(
    config: &Config,
) -> Result<(PgPool, redis::aio::ConnectionManager), AppExitCode> {
    // --- 依赖连接：失败一律退出码 4 ---
    let db = match deps::connect_db(&config.database).await {
        Ok(pool) => pool,
        Err(error) => {
            tracing::error!(dependency = "postgresql", error = %error, "dependency unreachable; refusing to start");
            return Err(AppExitCode::DependencyUnavailable);
        }
    };

    let valkey = match deps::connect_valkey(&config.valkey).await {
        Ok(manager) => manager,
        Err(error) => {
            tracing::error!(dependency = "valkey", error = %error, "dependency unreachable; refusing to start");
            return Err(AppExitCode::DependencyUnavailable);
        }
    };

    if config.database.migrate_on_start {
        match sqlx::migrate!("./migrations").run(&db).await {
            Ok(()) => tracing::info!("database migrations applied"),
            Err(error) => {
                tracing::error!(error = %error, "database migration failed; refusing to start");
                return Err(AppExitCode::ConfigError);
            }
        }
    }

    Ok((db, valkey))
}

pub(super) fn authentication(
    config: &Config,
    db: PgPool,
    kv: Arc<dyn KvStore>,
    bootstrap_store: Arc<BootstrapTokenStore>,
) -> Result<Arc<AuthService>, AppExitCode> {
    // --- 认证服务的依赖装配 ---
    // 密码算法：配置里没启用或拼错就拒绝启动，而不是静默用默认值
    let password_algorithm = match password::Algorithm::parse(&config.auth.password_algorithm) {
        Some(algorithm) if algorithm.is_implemented() => algorithm,
        Some(algorithm) => {
            tracing::error!(
                algorithm = algorithm.as_str(),
                "configured password algorithm is not implemented yet"
            );
            return Err(AppExitCode::ConfigError);
        }
        None => {
            tracing::error!(
                configured = %config.auth.password_algorithm,
                "unknown password algorithm; expected one of: yescrypt"
            );
            return Err(AppExitCode::ConfigError);
        }
    };

    let tokens = match TokenIssuer::new(
        config.auth.jwt_secret.expose().as_bytes(),
        Duration::from_secs(config.auth.access_ttl_secs),
        config.auth.jwt_issuer.clone(),
        config.auth.jwt_audience.clone(),
    ) {
        Ok(issuer) => issuer,
        Err(error) => {
            tracing::error!(error = %error, "invalid JWT configuration");
            return Err(AppExitCode::ConfigError);
        }
    };

    let hasher = password::build_hasher(password_algorithm);
    tracing::info!(
        auth.password_algorithm = hasher.algorithm(),
        auth.access_ttl_secs = config.auth.access_ttl_secs,
        auth.refresh_ttl_secs = config.auth.refresh_ttl_secs,
        auth.cookie_secure = config.auth.cookie_secure,
        "authentication configured"
    );

    let auth_service = Arc::new(AuthService::new(
        Repo::new(db),
        Arc::clone(&kv),
        hasher,
        tokens,
        RefreshTokenStore::new(kv, Duration::from_secs(config.auth.refresh_ttl_secs)),
        bootstrap_store,
    ));

    Ok(auth_service)
}
