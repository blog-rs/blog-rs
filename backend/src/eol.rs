//! Dependency lifecycle checks and operator alerts.

use std::{future::Future, time::Duration};

use axum::body::Body;
use http_body_util::{BodyExt, Limited};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::{config::EolConfig, kv::KvStore};

mod cache;
mod report;
use cache::{persist_cache, read_cache};

/// EOL 生命周期数据缓存 1 小时；Valkey 缺失时立即回源（见 `read_cache`）。
const CACHE_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy)]
enum Product {
    PostgreSql,
    Valkey,
    Redis,
}

impl Product {
    fn name(self) -> &'static str {
        match self {
            Self::PostgreSql => "postgresql",
            Self::Valkey => "valkey",
            Self::Redis => "redis",
        }
    }

    fn strict(self, config: &EolConfig, safe_mode: bool) -> bool {
        safe_mode
            || config.strict_products.iter().any(|name| {
                name == self.name() || (matches!(self, Self::Redis) && name == "valkey")
            })
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum LifecycleDate {
    Date(Date),
    Known(bool),
}

impl LifecycleDate {
    fn date(&self) -> Option<Date> {
        match self {
            Self::Date(date) => Some(*date),
            Self::Known(_) => None,
        }
    }

    fn passed(&self, today: Date) -> bool {
        match self {
            Self::Date(date) => today > *date,
            Self::Known(passed) => *passed,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Cycle {
    cycle: String,
    latest: Option<String>,
    support: Option<LifecycleDate>,
    eol: Option<LifecycleDate>,
}

#[derive(Deserialize, Serialize)]
struct CachedCycles {
    fetched_at: Timestamp,
    cycles: Vec<Cycle>,
}

impl CachedCycles {
    fn current(&self, now: Timestamp) -> bool {
        Duration::try_from(now.duration_since(self.fetched_at)).is_ok_and(|age| age < CACHE_TTL)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Supported,
    Approaching,
    SupportEnded,
    Ended,
    Unknown,
    Unavailable,
}

impl Verdict {
    fn refuses_startup(self, strict: bool) -> bool {
        strict && matches!(self, Self::Ended | Self::Unknown | Self::Unavailable)
    }

    fn severity(self) -> Option<&'static str> {
        match self {
            Self::Supported => None,
            Self::Ended => Some("critical"),
            _ => Some("warning"),
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Supported => "dependency version is supported",
            Self::Approaching => "dependency version is approaching end of life",
            Self::SupportEnded => "mainstream support has ended",
            Self::Ended => "dependency version has reached end of life",
            Self::Unknown => "dependency version could not be matched to lifecycle data",
            Self::Unavailable => "lifecycle data is unavailable",
        }
    }
}

fn find_cycle<'a>(cycles: &'a [Cycle], version: &str) -> Option<&'a Cycle> {
    let fields: Vec<_> = version.split('.').collect();
    if fields
        .iter()
        .any(|field| field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let major = fields[0];
    let minor = fields.get(1).map(|minor| format!("{major}.{minor}"));
    cycles
        .iter()
        .find(|cycle| cycle.cycle == version || cycle.latest.as_deref() == Some(version))
        .or_else(|| {
            cycles
                .iter()
                .find(|cycle| minor.as_ref() == Some(&cycle.cycle))
        })
        .or_else(|| cycles.iter().find(|cycle| cycle.cycle == major))
}

fn classify(cycle: Option<&Cycle>, today: Date, alert_days: u32) -> Verdict {
    let Some(cycle) = cycle else {
        return Verdict::Unknown;
    };
    let Some(eol) = &cycle.eol else {
        return Verdict::Unknown;
    };
    if eol.passed(today) {
        Verdict::Ended
    } else if eol
        .date()
        .is_some_and(|date| i64::from((date - today).get_days()) <= i64::from(alert_days))
    {
        Verdict::Approaching
    } else if cycle
        .support
        .as_ref()
        .is_some_and(|support| support.passed(today))
    {
        Verdict::SupportEnded
    } else {
        Verdict::Supported
    }
}

trait EolSource {
    fn fetch(&self, product: Product) -> impl Future<Output = anyhow::Result<Vec<Cycle>>> + Send;
}

struct HttpEolSource {
    client: Client<HttpsConnector<HttpConnector>, Body>,
    timeout: Duration,
    retries: u32,
}

impl HttpEolSource {
    fn new(config: &EolConfig) -> Self {
        let mut transport = HttpConnector::new();
        transport.enforce_http(false);
        transport.set_connect_timeout(Some(Duration::from_secs(config.connect_timeout_secs)));
        let connector = HttpsConnectorBuilder::new()
            .with_webpki_roots()
            .https_only()
            .enable_http1()
            .wrap_connector(transport);
        Self {
            client: Client::builder(TokioExecutor::new()).build(connector),
            timeout: Duration::from_secs(config.total_timeout_secs),
            retries: config.max_retries,
        }
    }

    async fn fetch_once(&self, product: Product) -> anyhow::Result<Vec<Cycle>> {
        let request = axum::http::Request::get(format!(
            "https://endoflife.date/api/{}.json",
            product.name()
        ))
        .header(
            axum::http::header::USER_AGENT,
            concat!("blog-backend/", env!("CARGO_PKG_VERSION")),
        )
        .body(Body::empty())?;
        let response = self.client.request(request).await?;
        anyhow::ensure!(
            response.status().is_success(),
            "lifecycle API returned HTTP {}",
            response.status()
        );
        let body = Limited::new(response.into_body(), 256 * 1024)
            .collect()
            .await
            .map_err(|error| anyhow::anyhow!("could not read lifecycle data: {error}"))?;
        let cycles = serde_json::from_slice(&body.to_bytes())?;
        Ok(cycles)
    }
}

impl EolSource for HttpEolSource {
    async fn fetch(&self, product: Product) -> anyhow::Result<Vec<Cycle>> {
        for retry in 0..=self.retries {
            match tokio::time::timeout(self.timeout, self.fetch_once(product)).await {
                Ok(Ok(cycles)) => return Ok(cycles),
                Ok(Err(error)) if retry == self.retries => return Err(error),
                Err(error) if retry == self.retries => return Err(error.into()),
                _ => tokio::time::sleep(Duration::from_millis(250 * (1 << retry.min(5)))).await,
            }
        }
        Err(anyhow::anyhow!("lifecycle fetch did not complete"))
    }
}

/// Lifecycle checks against the running PostgreSQL and Valkey-compatible servers.
pub struct EolChecker {
    config: EolConfig,
    source: HttpEolSource,
    snapshot: tokio::sync::watch::Sender<String>,
    pending: bool,
}

impl EolChecker {
    /// Build the TLS client and store the lifecycle policy.
    #[must_use]
    pub fn new(config: EolConfig) -> Self {
        let source = HttpEolSource::new(&config);
        Self {
            config,
            source,
            snapshot: tokio::sync::watch::Sender::new(String::new()),
            pending: false,
        }
    }

    /// Latest complete batch for the private metrics listener, even if a push fails.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<String> {
        self.snapshot.subscribe()
    }

    /// Return whether any configured strict dependency failed its lifecycle check.
    pub async fn check(
        &mut self,
        db: &PgPool,
        valkey: &redis::aio::ConnectionManager,
        kv: &dyn KvStore,
        safe_mode: bool,
    ) -> bool {
        let postgres = async {
            let version = sqlx::query_scalar::<_, String>("SHOW server_version_num")
                .fetch_one(db)
                .await
                .map(|raw| postgres_version(&raw))
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not read PostgreSQL server version");
                    None
                });
            self.check_product(kv, Product::PostgreSql, version, safe_mode)
                .await
        };
        let cache = async {
            let mut conn = valkey.clone();
            let (product, version) = match redis::cmd("INFO")
                .arg("server")
                .query_async::<String>(&mut conn)
                .await
            {
                Ok(info) => cache_server_version(&info),
                Err(error) => {
                    tracing::warn!(%error, "could not read cache server version");
                    (Product::Valkey, None)
                }
            };
            self.check_product(kv, product, version, safe_mode).await
        };
        let (postgres, cache) = tokio::join!(postgres, cache);
        let reject = postgres.refuses_startup || cache.refuses_startup;
        self.publish(&[postgres, cache]).await;
        reject
    }

    async fn publish(&mut self, checks: &[report::Check]) {
        let snapshot = report::render(checks, self.config.recheck_interval_hours);
        self.snapshot.send_replace(snapshot.clone());
        self.pending = !report::push(&self.config, &snapshot).await;
    }

    /// A running service retries failed deliveries until the next complete check replaces them.
    #[must_use]
    pub fn delivery_pending(&self) -> bool {
        self.pending
    }

    /// Reuse the original check timestamp. A retry must never make an old verdict look fresh.
    pub async fn retry_delivery(&mut self) {
        if self.pending {
            let snapshot = self.snapshot.borrow().clone();
            self.pending = !report::push(&self.config, &snapshot).await;
        }
    }

    async fn check_product(
        &self,
        kv: &dyn KvStore,
        product: Product,
        version: Option<String>,
        safe_mode: bool,
    ) -> report::Check {
        let strict = product.strict(&self.config, safe_mode);
        let now = Timestamp::now();
        let version = version.as_deref();
        let (cycles, source) = match version {
            None => (None, "version probe"),
            Some(_) => lifecycle_data(&self.source, &self.config, kv, product, strict, now).await,
        };
        let cycle = version
            .zip(cycles.as_deref())
            .and_then(|(version, cycles)| find_cycle(cycles, version));
        let today = TimeZone::UTC.to_datetime(now).date();
        let verdict = if version.is_some() && cycles.is_none() {
            Verdict::Unavailable
        } else {
            classify(cycle, today, self.config.alert_days_before)
        };
        let refuses_startup = verdict.refuses_startup(strict);
        let product = product.name();
        let eol = cycle
            .and_then(|c| c.eol.as_ref())
            .and_then(LifecycleDate::date);
        let support = cycle
            .and_then(|c| c.support.as_ref())
            .and_then(LifecycleDate::date);
        let version = version.unwrap_or("unknown");
        let days_remaining = eol.map(|end| (end - today).get_days());
        let details = serde_json::json!({
            "product": product,
            "server_version": version,
            "matched_cycle": cycle.map(|cycle| cycle.cycle.as_str()),
            "support": support,
            "eol": eol,
            "days_remaining": days_remaining,
            "verdict": format!("{verdict:?}"),
            "source": source,
        });
        metrics::counter!("blog_eol_checks_total", "product" => product, "source" => source)
            .increment(1);
        let description = verdict.description();
        if refuses_startup {
            tracing::error!(eol.details = %details, "{description}");
        } else if let Some(severity) = verdict.severity() {
            tracing::warn!(eol.details = %details, eol.severity = severity, "{description}");
        } else {
            tracing::info!(eol.details = %details, "{description}");
        }
        report::Check {
            product,
            verdict,
            eol,
            refuses_startup,
        }
    }
}

async fn lifecycle_data(
    source: &impl EolSource,
    config: &EolConfig,
    kv: &dyn KvStore,
    product: Product,
    strict: bool,
    now: Timestamp,
) -> (Option<Vec<Cycle>>, &'static str) {
    let key = format!("eol:cache:{}", product.name());
    let path = config.cache_dir.join(format!("{}.json", product.name()));
    if !strict && let Some(cached) = read_cache(kv, &key, &path, now, false).await {
        return (Some(cached), "cache");
    }
    match source.fetch(product).await {
        Ok(cycles) => {
            let cache = CachedCycles {
                fetched_at: Timestamp::now(),
                cycles,
            };
            persist_cache(kv, &key, &path, product, &cache).await;
            (Some(cache.cycles), "live")
        }
        Err(error) => {
            tracing::warn!(%error, eol.product = product.name(), "lifecycle fetch failed");
            // 回源失败时允许用新鲜副本兜底：非严格模式用磁盘；严格模式需显式 opt-in。
            if (!strict || config.allow_stale_cache)
                && let Some(cached) = read_cache(kv, &key, &path, now, true).await
            {
                return (Some(cached), "cache");
            }
            (None, "unavailable")
        }
    }
}

fn postgres_version(raw: &str) -> Option<String> {
    let number = raw.parse::<u32>().ok()?;
    let major = number / 10000;
    let patch = number % 100;
    if major >= 10 {
        Some(format!("{major}.{}", number % 10000))
    } else {
        Some(format!("{major}.{}.{patch}", number / 100 % 100))
    }
}

fn cache_server_version(info: &str) -> (Product, Option<String>) {
    let read = |key: &str| {
        info.lines().find_map(|line| {
            let (field, version) = line.split_once(':')?;
            (field == key && !version.trim().is_empty()).then(|| version.trim().to_owned())
        })
    };
    if let Some(version) = read("valkey_version") {
        (Product::Valkey, Some(version))
    } else if let Some(version) = read("redis_version") {
        (Product::Redis, Some(version))
    } else {
        (Product::Valkey, None)
    }
}

#[cfg(test)]
mod tests;
