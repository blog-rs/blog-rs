use super::{Config, ConfigError, Result, StorageBackend};

impl Config {
    /// 生产环境禁止静默进入 dev 模式；本地存储禁止用于多实例。
    ///
    /// # Errors
    /// 组合非法时返回 [`ConfigError::Combination`]。
    pub fn validate(&self) -> Result<()> {
        if !super::valid_origin(&self.auth.public_base_url) {
            return Err(ConfigError::Combination(
                "BLOG_PUBLIC_BASE_URL must be an HTTP(S) origin".into(),
            ));
        }
        self.validate_build_access()?;
        self.validate_storage()?;
        self.validate_eol()?;
        self.validate_pushgateway()?;
        self.validate_production()?;
        self.validate_auth()?;
        self.validate_telemetry()?;
        Ok(())
    }

    fn validate_build_access(&self) -> Result<()> {
        if !(1..=60_000).contains(&self.http.ci_reads_per_minute) {
            return Err(ConfigError::Combination(
                "BLOG_CI_READS_PER_MINUTE must be in 1..=60000".into(),
            ));
        }
        if let Some(value) = &self.http.ci_token_sha256 {
            let hash = value.expose();
            if hash.len() != 64
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return Err(ConfigError::Combination(
                    "BLOG_CI_TOKEN_SHA256 must be a lowercase SHA-256 hex digest".into(),
                ));
            }
        }
        Ok(())
    }

    fn validate_storage(&self) -> Result<()> {
        if self.ha.multi_instance && self.ha.storage_backend == StorageBackend::Local {
            return Err(ConfigError::Combination(
                "`BLOG_HA_MULTI_INSTANCE=true` cannot be combined with `BLOG_STORAGE_BACKEND=local`: \
                 locally stored media files are only visible on a single node, so load balancing \
                 would hit 404s (see DESIGN section 10.6.2)"
                    .to_owned(),
            ));
        }
        if self.ha.storage_backend == StorageBackend::S3 {
            return Err(ConfigError::Combination(
                "BLOG_STORAGE_BACKEND=s3 is unavailable in this build; configure local storage and a single backend instance"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    fn validate_eol(&self) -> Result<()> {
        if self.eol.connect_timeout_secs == 0
            || self.eol.total_timeout_secs == 0
            || self.eol.recheck_interval_hours == 0
            || self.eol.recheck_interval_hours.checked_mul(3600).is_none()
        {
            return Err(ConfigError::Combination(
                "EOL timeouts and recheck interval must be positive, representable durations"
                    .to_owned(),
            ));
        }
        if let Some(product) = self
            .eol
            .strict_products
            .iter()
            .find(|product| !matches!(product.as_str(), "postgresql" | "valkey" | "redis"))
        {
            return Err(ConfigError::Combination(format!(
                "unknown product in BLOG_EOL_STRICT_PRODUCTS: {product}"
            )));
        }
        Ok(())
    }

    fn validate_pushgateway(&self) -> Result<()> {
        let url = self.eol.pushgateway_url.as_deref();
        if url.is_some_and(|v| !super::valid_origin(v)) {
            return Err(ConfigError::Combination(
                "BLOG_EOL_PUSHGATEWAY_URL must be an HTTP(S) origin without credentials or a path"
                    .into(),
            ));
        }
        if let Some(token) = &self.eol.pushgateway_token
            && (!url.is_some_and(|v| v.starts_with("https://")) || !valid_token(token))
        {
            return Err(ConfigError::Combination(
                "BLOG_EOL_PUSHGATEWAY_TOKEN requires HTTPS and a visible ASCII token".into(),
            ));
        }
        let label = &self.eol.monitoring_site;
        if !(1..=128).contains(&label.len())
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ConfigError::Combination(
                "BLOG_MONITORING_SITE must match [a-zA-Z0-9_-]{1,128}".into(),
            ));
        }
        Ok(())
    }

    fn validate_production(&self) -> Result<()> {
        if self.app.env.is_prod() && self.app.dev_mode && !self.app.allow_dev_mode_in_prod {
            return Err(ConfigError::Combination(
                "dev mode is not allowed when BLOG_ENV=prod; if you really need it, set \
                 BLOG_ALLOW_DEV_MODE_IN_PROD=true and accept the risk"
                    .to_owned(),
            ));
        }

        if self.app.env.is_prod()
            && self.http.trust_forwarded_headers
            && self.http.trusted_proxies.is_empty()
        {
            return Err(ConfigError::Combination(
                "BLOG_TRUSTED_PROXIES (a CIDR list) is required when trusting X-Forwarded-For in production, \
                 otherwise anyone can spoof the client IP and bypass rate limiting and audit (see DESIGN section 10.7)"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    fn validate_auth(&self) -> Result<()> {
        if !matches!(
            self.auth.two_factor_policy.as_str(),
            "off" | "admins" | "all"
        ) {
            return Err(ConfigError::Combination(format!(
                "BLOG_2FA_POLICY must be off, admins or all, got {}",
                self.auth.two_factor_policy
            )));
        }

        // 规格书 §7.3：access token ≤ 15 分钟；refresh token 7–30 天
        if self.auth.access_ttl_secs == 0 || self.auth.access_ttl_secs > 900 {
            return Err(ConfigError::Combination(format!(
                "BLOG_ACCESS_TTL_SECS must be within 1..=900, got {}",
                self.auth.access_ttl_secs
            )));
        }
        const WEEK: u64 = 7 * 24 * 3600;
        const MONTH: u64 = 30 * 24 * 3600;
        if self.auth.refresh_ttl_secs < WEEK || self.auth.refresh_ttl_secs > MONTH {
            return Err(ConfigError::Combination(format!(
                "BLOG_REFRESH_TTL_SECS must be within {WEEK}..={MONTH} (7–30 days), got {}",
                self.auth.refresh_ttl_secs
            )));
        }
        if !self.app.dev_mode && !self.auth.cookie_secure {
            return Err(ConfigError::Combination(
                "BLOG_COOKIE_SECURE=false is only allowed in dev mode; production cookies                  must be Secure"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    fn validate_telemetry(&self) -> Result<()> {
        if self.telemetry.log_filter.trim().is_empty() {
            return Err(ConfigError::Combination(
                "`BLOG_LOG_FILTER` must not be empty".to_owned(),
            ));
        }

        let Some(addr) = self.telemetry.metrics_bind else {
            return Ok(());
        };
        if addr.port() == 0 || addr.port() == self.http.bind.port() {
            return Err(ConfigError::Combination(
                "BLOG_METRICS_BIND must use a dedicated nonzero port".into(),
            ));
        }
        if let Some(token) = &self.telemetry.metrics_token {
            if !valid_token(token) {
                return Err(ConfigError::Combination(
                    "BLOG_METRICS_TOKEN must be a visible ASCII token".into(),
                ));
            }
        } else if !addr.ip().is_loopback()
            || (self.app.env.is_prod() && !self.telemetry.metrics_allow_unauthenticated)
        {
            return Err(ConfigError::Combination(
                "BLOG_METRICS_BIND requires BLOG_METRICS_TOKEN. Unauthenticated production scrapes require loopback and BLOG_METRICS_ALLOW_UNAUTHENTICATED=true".into(),
            ));
        }
        Ok(())
    }
}

fn valid_token(value: &super::Secret) -> bool {
    let raw = value.expose().as_bytes();
    !raw.is_empty() && raw.iter().all(u8::is_ascii_graphic)
}
