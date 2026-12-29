use super::environment::{
    bool_env, env_or, opt_env, parse_cidrs, split_csv, u32_env, u64_env, usize_env,
};
use super::{
    AppConfig, AuthConfig, BootstrapConfig, Config, ConfigError, DatabaseConfig, Environment,
    EolConfig, HaConfig, HttpConfig, LogFormat, Result, Secret, StorageBackend, TelemetryConfig,
    ValkeyConfig,
};
use std::{net::SocketAddr, path::PathBuf};

impl Config {
    /// 从环境变量加载配置，未设置的选项使用内置默认值。
    ///
    /// # Errors
    /// 任一配置项缺失或非法时返回 [`ConfigError`]（调用方应以退出码 2 退出）。
    pub fn load() -> Result<Self> {
        let env = Environment::parse(opt_env("BLOG_ENV").as_deref().unwrap_or("dev"))?;

        let dev_mode = bool_env("BLOG_DEV_MODE", env == Environment::Dev)?;
        let allow_dev_mode_in_prod = bool_env("BLOG_ALLOW_DEV_MODE_IN_PROD", false)?;

        let config = Self {
            app: AppConfig {
                env,
                dev_mode,
                allow_dev_mode_in_prod,
                safe_mode: false,
            },
            http: Self::load_http()?,
            database: Self::load_database()?,
            valkey: Self::load_valkey()?,
            telemetry: Self::load_telemetry()?,
            auth: Self::load_auth(dev_mode)?,
            bootstrap: Self::load_bootstrap()?,
            eol: Self::load_eol()?,
            ha: Self::load_ha()?,
        };

        config.validate()?;
        Ok(config)
    }

    fn load_http() -> Result<HttpConfig> {
        let bind_raw = env_or("BLOG_HTTP_BIND", "0.0.0.0:8080");
        let bind = bind_raw
            .parse::<SocketAddr>()
            .map_err(|e| ConfigError::Invalid {
                key: "BLOG_HTTP_BIND".to_owned(),
                reason: e.to_string(),
            })?;

        let trusted_proxies =
            parse_cidrs(&env_or("BLOG_TRUSTED_PROXIES", ""), "BLOG_TRUSTED_PROXIES")?;
        let mut blocked_ips = super::default_blocked_ips();
        blocked_ips.extend(super::ip_block::parse_ip_or_cidrs(
            &env_or("BLOG_BLOCKED_IPS", ""),
            "BLOG_BLOCKED_IPS",
        )?);

        Ok(HttpConfig {
            ci_token_sha256: opt_env("BLOG_CI_TOKEN_SHA256").map(Secret::new),
            ci_reads_per_minute: u32_env("BLOG_CI_READS_PER_MINUTE", 1200)?,
            bind,
            // 2 MiB 图片加上 multipart 边界，默认放到 3 MiB。可用环境变量再收紧。
            body_limit_bytes: usize_env("BLOG_HTTP_BODY_LIMIT_BYTES", 3 * 1024 * 1024)?,
            request_timeout_secs: u64_env("BLOG_HTTP_REQUEST_TIMEOUT_SECS", 30)?,
            shutdown_timeout_secs: u64_env("BLOG_HTTP_SHUTDOWN_TIMEOUT_SECS", 30)?,
            trust_forwarded_headers: !trusted_proxies.is_empty(),
            trusted_proxies,
            blocked_ips,
        })
    }

    fn load_database() -> Result<DatabaseConfig> {
        Ok(DatabaseConfig {
            url: Secret::new(env_or(
                "BLOG_DATABASE_URL",
                "postgres://blog:blog@127.0.0.1:5432/blog",
            )),
            max_connections: u32_env("BLOG_DB_MAX_CONNECTIONS", 20)?,
            min_connections: u32_env("BLOG_DB_MIN_CONNECTIONS", 2)?,
            acquire_timeout_secs: u64_env("BLOG_DB_ACQUIRE_TIMEOUT_SECS", 5)?,
            migrate_on_start: bool_env("BLOG_DB_MIGRATE_ON_START", false)?,
        })
    }

    fn load_valkey() -> Result<ValkeyConfig> {
        Ok(ValkeyConfig {
            url: Secret::new(env_or("BLOG_VALKEY_URL", "redis://127.0.0.1:6379/0")),
            connections: u32_env("BLOG_VALKEY_CONNECTIONS", 4)?,
            timeout_ms: u64_env("BLOG_VALKEY_TIMEOUT_MS", 2_000)?,
        })
    }

    fn load_telemetry() -> Result<TelemetryConfig> {
        let default_format = if opt_env("BLOG_ENV").as_deref() == Some("prod") {
            "json"
        } else {
            "pretty"
        };
        let log_format = match env_or("BLOG_LOG_FORMAT", default_format).as_str() {
            "json" => LogFormat::Json,
            "pretty" => LogFormat::Pretty,
            other => {
                return Err(ConfigError::Invalid {
                    key: "BLOG_LOG_FORMAT".to_owned(),
                    reason: format!("only `json` or `pretty` is supported, got `{other}`"),
                });
            }
        };

        Ok(TelemetryConfig {
            log_format,
            log_filter: env_or("BLOG_LOG_FILTER", "info,blog_backend=debug,tower_http=info"),
            metrics_bind: opt_env("BLOG_METRICS_BIND")
                .map(|v| {
                    v.parse::<SocketAddr>().map_err(|e| ConfigError::Invalid {
                        key: "BLOG_METRICS_BIND".to_owned(),
                        reason: e.to_string(),
                    })
                })
                .transpose()?,
            metrics_token: opt_env("BLOG_METRICS_TOKEN").map(Secret::new),
            metrics_allow_unauthenticated: bool_env("BLOG_METRICS_ALLOW_UNAUTHENTICATED", false)?,
        })
    }

    /// 加载认证配置。
    ///
    /// JWT 密钥来源优先级：`BLOG_JWT_SECRET`（内联，**仅限本地开发**）→
    /// `BLOG_JWT_SECRET_FILE`（默认 `./run/jwt-secret`）。
    ///
    /// 密钥长度不足时**启动失败**（规格书 §7.3）。dev 模式下若文件不存在，
    /// 会生成一个并打 WARN；生产环境**不会**自动生成——自动造密钥会掩盖
    /// 部署时忘记注入密钥这一真实故障。
    fn load_auth(dev_mode: bool) -> Result<AuthConfig> {
        let secret = Self::load_jwt_secret(dev_mode)?;
        Ok(AuthConfig {
            jwt_secret: secret,
            jwt_issuer: env_or("BLOG_JWT_ISSUER", "blog-backend"),
            jwt_audience: env_or("BLOG_JWT_AUDIENCE", "blog-frontend"),
            access_ttl_secs: u64_env("BLOG_ACCESS_TTL_SECS", 900)?,
            refresh_ttl_secs: u64_env("BLOG_REFRESH_TTL_SECS", 7 * 24 * 3600)?,
            password_algorithm: env_or("BLOG_PASSWORD_ALGORITHM", "yescrypt"),
            two_factor_policy: env_or("BLOG_2FA_POLICY", "admins"),
            email_transport: env_or("BLOG_EMAIL_TRANSPORT", if dev_mode { "log" } else { "off" }),
            smtp_host: env_or("BLOG_SMTP_HOST", ""),
            smtp_port: u16::try_from(u64_env("BLOG_SMTP_PORT", 1025)?).unwrap_or(1025),
            smtp_username: Secret::new(env_or("BLOG_SMTP_USERNAME", "")),
            smtp_password: Secret::new(env_or("BLOG_SMTP_PASSWORD", "")),
            smtp_from: env_or("BLOG_SMTP_FROM", "blog@localhost"),
            public_base_url: env_or("BLOG_PUBLIC_BASE_URL", "http://127.0.0.1:4321")
                .trim_end_matches('/')
                .to_owned(),
            public_base_url_managed: opt_env("BLOG_PUBLIC_BASE_URL").is_some(),
            // dev 下不能开 Secure，否则 http://localhost 收不到 Cookie
            cookie_secure: bool_env("BLOG_COOKIE_SECURE", !dev_mode)?,
        })
    }

    fn load_jwt_secret(dev_mode: bool) -> Result<Secret> {
        // 密钥最小长度：HS256 的 256 bit
        const MIN_LEN: usize = 32;

        if let Some(inline) = opt_env("BLOG_JWT_SECRET") {
            if inline.len() < MIN_LEN {
                return Err(ConfigError::Invalid {
                    key: "BLOG_JWT_SECRET".to_owned(),
                    reason: format!("must be at least {MIN_LEN} bytes, got {}", inline.len()),
                });
            }
            tracing::warn!(
                "BLOG_JWT_SECRET is set inline; prefer BLOG_JWT_SECRET_FILE so the secret                  does not end up in process listings or shell history"
            );
            return Ok(Secret::new(inline));
        }

        let path = PathBuf::from(env_or("BLOG_JWT_SECRET_FILE", "./run/jwt-secret"));

        match std::fs::read_to_string(&path) {
            Ok(raw) => {
                let trimmed = raw.trim();
                if trimmed.len() < MIN_LEN {
                    return Err(ConfigError::Invalid {
                        key: "BLOG_JWT_SECRET_FILE".to_owned(),
                        reason: format!(
                            "secret in {} must be at least {MIN_LEN} bytes, got {}",
                            path.display(),
                            trimmed.len()
                        ),
                    });
                }
                Ok(Secret::new(trimmed.to_owned()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && dev_mode => {
                // 仅 dev：生成一个并落盘，省去本地开发的样板步骤
                let generated =
                    crate::auth::codec::to_hex(&crate::auth::codec::random_bytes::<32>());
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent).map_err(|e| ConfigError::Invalid {
                        key: "BLOG_JWT_SECRET_FILE".to_owned(),
                        reason: format!("cannot create {}: {e}", parent.display()),
                    })?;
                }
                std::fs::write(&path, &generated).map_err(|e| ConfigError::Invalid {
                    key: "BLOG_JWT_SECRET_FILE".to_owned(),
                    reason: format!("cannot write {}: {e}", path.display()),
                })?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                }
                tracing::warn!(
                    path = %path.display(),
                    "generated a development JWT secret because none existed;                      production must inject BLOG_JWT_SECRET(_FILE) explicitly"
                );
                Ok(Secret::new(generated))
            }
            Err(error) => Err(ConfigError::Invalid {
                key: "BLOG_JWT_SECRET_FILE".to_owned(),
                reason: format!("cannot read {}: {error}", path.display()),
            }),
        }
    }

    fn load_bootstrap() -> Result<BootstrapConfig> {
        Ok(BootstrapConfig {
            token_file: PathBuf::from(env_or("BOOTSTRAP_TOKEN_FILE", "./run/bootstrap-token")),
            rotate_secs: u64_env("BOOTSTRAP_ROTATE_SECS", 300)?,
            log_token: bool_env("BOOTSTRAP_LOG_TOKEN", true)?,
        })
    }

    fn load_eol() -> Result<EolConfig> {
        Ok(EolConfig {
            pushgateway_url: opt_env("BLOG_EOL_PUSHGATEWAY_URL"),
            pushgateway_token: opt_env("BLOG_EOL_PUSHGATEWAY_TOKEN").map(Secret::new),
            monitoring_site: env_or("BLOG_MONITORING_SITE", "blog"),
            allow_stale_cache: bool_env("BLOG_EOL_ALLOW_STALE_CACHE", false)?,
            cache_dir: PathBuf::from(env_or("BLOG_EOL_CACHE_DIR", "./run/eol-cache")),
            connect_timeout_secs: u64_env("BLOG_EOL_CONNECT_TIMEOUT_SECS", 3)?,
            total_timeout_secs: u64_env("BLOG_EOL_TOTAL_TIMEOUT_SECS", 10)?,
            max_retries: u32_env("BLOG_EOL_MAX_RETRIES", 2)?,
            alert_days_before: u32_env("BLOG_EOL_ALERT_DAYS_BEFORE", 30)?,
            recheck_interval_hours: u64_env("BLOG_EOL_RECHECK_INTERVAL_HOURS", 1)?,
            strict_products: split_csv(&env_or("BLOG_EOL_STRICT_PRODUCTS", "")),
        })
    }

    fn load_ha() -> Result<HaConfig> {
        let backend = match env_or("BLOG_STORAGE_BACKEND", "local").as_str() {
            "local" => StorageBackend::Local,
            "s3" => StorageBackend::S3,
            other => {
                return Err(ConfigError::Invalid {
                    key: "BLOG_STORAGE_BACKEND".to_owned(),
                    reason: format!("only `local` or `s3` is supported, got `{other}`"),
                });
            }
        };

        Ok(HaConfig {
            multi_instance: bool_env("BLOG_HA_MULTI_INSTANCE", false)?,
            storage_backend: backend,
        })
    }
}
