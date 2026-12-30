use super::cache::write_cache;
use super::*;
use crate::kv::MemoryKv;

struct OfflineSource;

impl EolSource for OfflineSource {
    async fn fetch(&self, _: Product) -> anyhow::Result<Vec<Cycle>> {
        anyhow::bail!("fixture has no network")
    }
}

struct StaticSource(Vec<Cycle>);

impl EolSource for StaticSource {
    async fn fetch(&self, _: Product) -> anyhow::Result<Vec<Cycle>> {
        Ok(self.0.clone())
    }
}

fn test_config() -> EolConfig {
    EolConfig {
        pushgateway_url: None,
        pushgateway_token: None,
        monitoring_site: "blog".to_owned(),
        allow_stale_cache: false,
        cache_dir: std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
        connect_timeout_secs: 3,
        total_timeout_secs: 10,
        max_retries: 2,
        alert_days_before: 30,
        recheck_interval_hours: 1,
        strict_products: Vec::new(),
    }
}

fn test_cycles() -> Vec<Cycle> {
    serde_json::from_str(
        r#"[
        {"cycle":"9.2","latest":"9.2.0","support":"2028-04-01","eol":"2028-06-01"},
        {"cycle":"9.1","latest":"9.1.3","support":"2025-04-01","eol":"2027-06-01"},
        {"cycle":"9.0","latest":"9.0.8","eol":true},
        {"cycle":"8","latest":"8.7","eol":false}
    ]"#,
    )
    .unwrap()
}

#[test]
fn strict_startup_policy_uses_the_matched_dependency_cycle() {
    let today = Date::new(2026, 11, 29).unwrap();
    let cycles = test_cycles();
    let classify_version = |version| classify(find_cycle(&cycles, version), today, 30);
    assert_eq!(classify_version("9.2.1"), Verdict::Supported);
    assert_eq!(classify_version("9.1.3"), Verdict::SupportEnded);
    assert_eq!(classify_version("9.0.0"), Verdict::Ended);
    assert_eq!(classify_version("8.6"), Verdict::Supported);
    assert_eq!(classify_version("9.3.1"), Verdict::Unknown);
    for failure in [Verdict::Ended, Verdict::Unknown, Verdict::Unavailable] {
        assert!(failure.refuses_startup(true));
        assert!(!failure.refuses_startup(false));
    }
    assert!(!Verdict::SupportEnded.refuses_startup(true));
    assert_eq!(
        classify(
            find_cycle(&cycles, "9.2.0"),
            Date::new(2028, 6, 1).unwrap(),
            30
        ),
        Verdict::Approaching
    );
}

#[tokio::test]
async fn missing_valkey_cache_forces_live_fetch_even_with_fresh_disk_copy() {
    let now = Timestamp::now();
    // 回源会以“当前时刻”重写磁盘副本；评估时间略晚于写入，避免负年龄被拒。
    let eval_now = now + jiff::SignedDuration::from_secs(1);
    let config = test_config();
    let serialized = serde_json::to_string(&CachedCycles {
        fetched_at: now,
        cycles: test_cycles(),
    })
    .unwrap();
    write_cache(&config.cache_dir.join("valkey.json"), &serialized)
        .await
        .unwrap();

    // Valkey 键缺失：即使磁盘副本新鲜，也必须立即回源。
    let (cycles, source) = lifecycle_data(
        &StaticSource(test_cycles()),
        &config,
        &MemoryKv::new(),
        Product::Valkey,
        false,
        eval_now,
    )
    .await;
    assert!(cycles.is_some());
    assert_eq!(source, "live");

    // 回源失败时，非严格模式允许用新鲜磁盘副本兜底。
    let (cycles, source) = lifecycle_data(
        &OfflineSource,
        &config,
        &MemoryKv::new(),
        Product::Valkey,
        false,
        eval_now,
    )
    .await;
    assert!(cycles.is_some());
    assert_eq!(source, "cache");

    // 严格模式且未显式允许陈旧缓存：回源失败必须 fail-closed。
    let (cycles, _) = lifecycle_data(
        &OfflineSource,
        &config,
        &MemoryKv::new(),
        Product::Valkey,
        true,
        eval_now,
    )
    .await;
    assert!(cycles.is_none());
}

#[tokio::test]
async fn unavailable_strict_api_only_accepts_fresh_cache_with_opt_in() {
    let kv = MemoryKv::new();
    let now = Timestamp::now();
    let mut config = test_config();
    config.recheck_interval_hours = 24;
    let key = "eol:cache:valkey";
    let serialized = serde_json::to_string(&CachedCycles {
        fetched_at: now,
        cycles: test_cycles(),
    })
    .unwrap();
    kv.set_ex(key, &serialized, CACHE_TTL).await.unwrap();
    assert!(
        lifecycle_data(&OfflineSource, &config, &kv, Product::Valkey, true, now)
            .await
            .0
            .is_none()
    );

    config.allow_stale_cache = true;
    assert_eq!(
        lifecycle_data(&OfflineSource, &config, &kv, Product::Valkey, true, now)
            .await
            .1,
        "cache"
    );
    let expired = now + jiff::SignedDuration::from_hours(24);
    assert!(
        lifecycle_data(&OfflineSource, &config, &kv, Product::Valkey, true, expired)
            .await
            .0
            .is_none()
    );
}

#[test]
fn versions_are_read_from_both_dependency_formats() {
    assert_eq!(postgres_version("170011").as_deref(), Some("17.11"));
    assert_eq!(postgres_version("90624").as_deref(), Some("9.6.24"));
    assert_eq!(postgres_version("unknown"), None);
    let (product, version) =
        cache_server_version("redis_version:7.2.4\r\nvalkey_version:8.1.0\r\n");
    assert_eq!(product.name(), "valkey");
    assert_eq!(version.as_deref(), Some("8.1.0"));
    let (product, version) = cache_server_version("redis_version:7.2.4\r\n");
    assert_eq!(product.name(), "redis");
    assert_eq!(version.as_deref(), Some("7.2.4"));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn lifecycle_batch_replaces_alerts_and_clears_recovered_status(db: PgPool) {
    use axum::{Router, routing::put};
    use tokio::sync::mpsc;
    let (sent, mut received) = mpsc::channel(4);
    let receiver = Router::new().route(
        "/metrics/job/blog-eol/blog_site/test-site",
        put(move |body: String| async move {
            sent.send(body).await.unwrap();
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = test_config();
    config.pushgateway_url = Some(format!("http://{}", listener.local_addr().unwrap()));
    config.monitoring_site = "test-site".into();
    let task = tokio::spawn(async { axum::serve(listener, receiver).await.unwrap() });
    let client = redis::Client::open(std::env::var("BLOG_TEST_VALKEY_URL").unwrap()).unwrap();
    let valkey = redis::aio::ConnectionManager::new(client).await.unwrap();
    let kv = MemoryKv::new();
    let mut checker = EolChecker::new(config);
    let version = sqlx::query_scalar::<_, String>("SHOW server_version_num")
        .fetch_one(&db)
        .await
        .unwrap();
    let major = postgres_version(&version)
        .unwrap()
        .split('.')
        .next()
        .unwrap()
        .to_owned();
    for ended in [true, false] {
        for product in ["postgresql", "valkey", "redis"] {
            let cache = serde_json::json!({"fetched_at":Timestamp::now(),"cycles":[{"cycle":major,"eol":ended}]});
            kv.set_ex(
                &format!("eol:cache:{product}"),
                &cache.to_string(),
                CACHE_TTL,
            )
            .await
            .unwrap();
        }
        assert!(!checker.check(&db, &valkey, &kv, false).await);
        let alerts = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM alerts")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(alerts, 0);
        let snapshot = tokio::time::timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(snapshot.contains("blog_eol_last_check_timestamp_seconds"));
        assert!(!snapshot.contains("blog_http_"));
        assert!(snapshot.ends_with('\n'));
        let postgres = snapshot
            .lines()
            .find(|line| {
                line.starts_with("blog_dependency_eol_status{")
                    && line.contains("product=\"postgresql\"")
            })
            .unwrap();
        assert_eq!(postgres.contains("verdict=\"ended\""), ended);
        assert_eq!(postgres.contains("verdict=\"supported\""), !ended);
    }
    task.abort();
}

#[tokio::test]
async fn failed_delivery_keeps_the_original_snapshot_for_scraping_and_retry() {
    use axum::{Router, http::StatusCode, routing::put};
    use tokio::sync::mpsc;
    let (sent, mut received) = mpsc::channel(4);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = test_config();
    config.pushgateway_url = Some(format!("http://{}", listener.local_addr().unwrap()));
    config.monitoring_site = "one".into();
    let receiver = Router::new().route(
        "/metrics/job/blog-eol/blog_site/one",
        put(move |body: String| async move {
            sent.send(body).await.unwrap();
            if sent.capacity() > 1 {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::ACCEPTED
            }
        }),
    );
    let task = tokio::spawn(async { axum::serve(listener, receiver).await.unwrap() });
    let mut checker = EolChecker::new(config);
    let scrape = checker.subscribe();
    let failed = report::Check {
        product: "postgresql",
        verdict: Verdict::Unavailable,
        eol: None,
        refuses_startup: true,
    };
    checker.publish(&[failed]).await;
    assert!(checker.delivery_pending());
    let body = scrape.borrow().clone();
    assert!(body.contains("verdict=\"unavailable\""));
    assert!(body.contains("blog_dependency_eol_strict_failure{product=\"postgresql\"} 1"));
    checker.retry_delivery().await;
    assert!(!checker.delivery_pending());
    for _ in 0..3 {
        assert_eq!(received.try_recv().unwrap(), body);
    }
    assert!(received.try_recv().is_err());
    task.abort();
}
