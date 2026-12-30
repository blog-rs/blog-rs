use super::{Config, LogFormat, StorageBackend};

impl Config {
    /// 打印脱敏后的最终配置（JSON 单行），供启动日志使用。
    ///
    /// 敏感字段（数据库/Valkey 连接串、metrics token）由 [`super::Secret`] 的 `Debug`/`Display`
    /// 实现统一替换为 `***`，此处不需要额外处理。
    #[must_use]
    pub fn redacted(&self) -> serde_json::Value {
        serde_json::json!({
            "app": {
                "env": self.app.env.to_string(),
                "dev_mode": self.app.dev_mode,
                "allow_dev_mode_in_prod": self.app.allow_dev_mode_in_prod,
                "safe_mode": self.app.safe_mode,
            },
            "http": {
                "bind": self.http.bind.to_string(),
                "body_limit_bytes": self.http.body_limit_bytes,
                "request_timeout_secs": self.http.request_timeout_secs,
                "shutdown_timeout_secs": self.http.shutdown_timeout_secs,
                "trust_forwarded_headers": self.http.trust_forwarded_headers,
                "trusted_proxies": self.http.trusted_proxies.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "blocked_ips": self.http.blocked_ips.iter().map(ToString::to_string).collect::<Vec<_>>(),
            },
            "database": {
                "url": self.database.url.expose_redacted(),
                "max_connections": self.database.max_connections,
                "min_connections": self.database.min_connections,
                "acquire_timeout_secs": self.database.acquire_timeout_secs,
                "migrate_on_start": self.database.migrate_on_start,
            },
            "valkey": {
                "url": self.valkey.url.expose_redacted(),
                "connections": self.valkey.connections,
                "timeout_ms": self.valkey.timeout_ms,
            },
            "telemetry": {
                "log_format": match self.telemetry.log_format {
                    LogFormat::Json => "json",
                    LogFormat::Pretty => "pretty",
                },
                "log_filter": self.telemetry.log_filter,
                "metrics_bind": self.telemetry.metrics_bind,
                "metrics_token_set": self.telemetry.metrics_token.is_some(),
                "metrics_allow_unauthenticated": self.telemetry.metrics_allow_unauthenticated,
            },
            "auth": {
                "jwt_secret_set": !self.auth.jwt_secret.expose().is_empty(),
                "jwt_issuer": self.auth.jwt_issuer,
                "jwt_audience": self.auth.jwt_audience,
                "access_ttl_secs": self.auth.access_ttl_secs,
                "refresh_ttl_secs": self.auth.refresh_ttl_secs,
                "password_algorithm": self.auth.password_algorithm,
                "two_factor_policy": self.auth.two_factor_policy,
                "email_transport": self.auth.email_transport,
                "smtp_host": self.auth.smtp_host,
                "smtp_from": self.auth.smtp_from,
                "cookie_secure": self.auth.cookie_secure,
            },
            "bootstrap": {
                "token_file": self.bootstrap.token_file.display().to_string(),
                "rotate_secs": self.bootstrap.rotate_secs,
                "log_token": self.bootstrap.log_token,
            },
            "eol": {
                "pushgateway_enabled": self.eol.pushgateway_url.is_some(),
                "pushgateway_token_set": self.eol.pushgateway_token.is_some(),
                "monitoring_site": self.eol.monitoring_site,
                "allow_stale_cache": self.eol.allow_stale_cache,
                "cache_dir": self.eol.cache_dir.display().to_string(),
                "connect_timeout_secs": self.eol.connect_timeout_secs,
                "total_timeout_secs": self.eol.total_timeout_secs,
                "max_retries": self.eol.max_retries,
                "alert_days_before": self.eol.alert_days_before,
                "recheck_interval_hours": self.eol.recheck_interval_hours,
                "strict_products": self.eol.strict_products,
            },
            "ha": {
                "multi_instance": self.ha.multi_instance,
                "storage_backend": match self.ha.storage_backend {
                    StorageBackend::Local => "local",
                    StorageBackend::S3 => "s3",
                },
            },
        })
    }
}
