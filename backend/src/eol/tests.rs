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
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let serialized = serde_json::to_string(&CachedCycles {
        fetched_at: now,
        cycles: test_cycles(),
    })
    .unwrap();
    write_cache(&dir.join("valkey.json"), &serialized)
        .await
        .unwrap();

    let config = EolConfig {
        allow_stale_cache: false,
        cache_dir: dir,
        connect_timeout_secs: 3,
        total_timeout_secs: 10,
        max_retries: 2,
        alert_days_before: 30,
        recheck_interval_hours: 1,
        strict_products: Vec::new(),
    };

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
    let mut config = EolConfig {
        allow_stale_cache: false,
        cache_dir: std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
        connect_timeout_secs: 3,
        total_timeout_secs: 10,
        max_retries: 2,
        alert_days_before: 30,
        recheck_interval_hours: 24,
        strict_products: Vec::new(),
    };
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
#[ignore = "requires PostgreSQL"]
async fn repeated_lifecycle_alerts_are_deduplicated(pool: PgPool) -> Result<(), sqlx::Error> {
    let subject = "postgresql fixture";
    let warning = serde_json::json!({"verdict": "Approaching"});
    let (first, second) = tokio::join!(
        record_alert(&pool, subject, "warning", "fixture warning", &warning),
        record_alert(&pool, subject, "warning", "fixture warning", &warning)
    );
    first?;
    second?;
    let ended = serde_json::json!({"verdict": "Ended"});
    record_alert(&pool, subject, "critical", "fixture critical", &ended).await?;
    let alerts: Vec<String> =
        sqlx::query_scalar("SELECT severity FROM alerts WHERE subject = $1 ORDER BY id")
            .bind(subject)
            .fetch_all(&pool)
            .await?;
    assert_eq!(alerts, ["warning", "critical"]);
    Ok(())
}
