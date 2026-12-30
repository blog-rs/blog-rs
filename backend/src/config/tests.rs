use super::environment::{parse_cidrs, split_csv};
use super::*;

#[test]
fn csv_split_ignores_blank_entries() {
    assert_eq!(split_csv(" a , ,b "), vec!["a".to_owned(), "b".to_owned()]);
}

#[test]
fn cidr_parsing_rejects_garbage() {
    assert!(parse_cidrs("10.0.0.0/8", "X").is_ok());
    assert!(parse_cidrs("not-a-cidr", "X").is_err());
}

#[test]
fn environment_parsing_is_case_insensitive() {
    assert_eq!(Environment::parse("PROD").unwrap(), Environment::Prod);
    assert_eq!(Environment::parse("Dev").unwrap(), Environment::Dev);
    assert!(Environment::parse("nope").is_err());
}

#[test]
fn local_storage_with_multi_instance_is_rejected() {
    let mut config = test_config();
    config.ha.multi_instance = true;
    config.ha.storage_backend = StorageBackend::Local;
    assert!(config.validate().is_err());
}

#[test]
fn unavailable_s3_storage_is_rejected() {
    let mut config = test_config();
    config.ha.storage_backend = StorageBackend::S3;
    assert!(
        config
            .validate()
            .unwrap_err()
            .to_string()
            .contains("s3 is unavailable")
    );
}

#[test]
fn eol_validation_checks_interval_and_product_names() {
    let mut config = test_config();
    config.eol.recheck_interval_hours = u64::MAX;
    assert!(config.validate().is_err());

    config.eol.recheck_interval_hours = 1;
    config.eol.strict_products = vec!["unknown".into()];
    assert!(config.validate().is_err());

    config.eol.strict_products = vec!["postgresql".into(), "valkey".into(), "redis".into()];
    assert!(config.validate().is_ok());
}

#[test]
fn prod_without_trusted_proxies_but_trusting_xff_is_rejected() {
    let mut config = test_config();
    config.app.env = Environment::Prod;
    config.app.dev_mode = false;
    config.auth.cookie_secure = true;
    config.http.trust_forwarded_headers = true;
    assert!(
        config
            .validate()
            .unwrap_err()
            .to_string()
            .contains("BLOG_TRUSTED_PROXIES")
    );

    config.http.trusted_proxies = vec!["127.0.0.1/32".parse().unwrap()];
    assert!(config.validate().is_ok());
}

#[test]
fn production_anonymous_scrapes_require_loopback_and_opt_in() {
    let mut config = test_config();
    config.app.env = Environment::Prod;
    // 置为 prod 后必须同时关掉 dev 模式并打开 Secure Cookie，
    // 否则会先撞上「生产禁止 dev 模式」或「生产必须 Secure Cookie」那两条规则
    config.app.dev_mode = false;
    config.auth.cookie_secure = true;
    config.telemetry.metrics_token = None;
    config.telemetry.metrics_allow_unauthenticated = false;
    assert!(
        config.validate().is_err(),
        "prod 下不配令牌又未显式承认，应拒绝启动"
    );

    config.telemetry.metrics_bind = None;
    assert!(
        config.validate().is_ok(),
        "disabled listeners need no credential"
    );
    config.telemetry.metrics_allow_unauthenticated = true;
    config.telemetry.metrics_bind = Some("127.0.0.1:9464".parse().unwrap());
    assert!(config.validate().is_ok());
    config.telemetry.metrics_bind = Some("0.0.0.0:9464".parse().unwrap());
    assert!(
        config.validate().is_err(),
        "remote access always requires a token"
    );

    // 非回环监听需要令牌。
    config.telemetry.metrics_allow_unauthenticated = false;
    config.telemetry.metrics_token = Some(Secret::new("t"));
    assert!(config.validate().is_ok());
}

#[test]
fn prod_requires_secure_cookies() {
    let mut config = test_config();
    config.app.env = Environment::Prod;
    config.app.dev_mode = false;
    config.auth.cookie_secure = false;
    config.telemetry.metrics_token = Some(Secret::new("t"));

    assert!(
        config.validate().is_err(),
        "生产环境必须拒绝非 Secure 的认证 Cookie"
    );

    config.auth.cookie_secure = true;
    assert!(config.validate().is_ok());
}

#[test]
fn token_ttls_are_bounded() {
    // access token 必须 ≤ 15 分钟
    let mut config = test_config();
    config.auth.access_ttl_secs = 901;
    assert!(config.validate().is_err());
    config.auth.access_ttl_secs = 0;
    assert!(config.validate().is_err());
    config.auth.access_ttl_secs = 900;
    assert!(config.validate().is_ok());

    // refresh token 必须落在 7–30 天
    let mut config = test_config();
    config.auth.refresh_ttl_secs = 6 * 24 * 3600;
    assert!(config.validate().is_err());
    config.auth.refresh_ttl_secs = 31 * 24 * 3600;
    assert!(config.validate().is_err());
    config.auth.refresh_ttl_secs = 30 * 24 * 3600;
    assert!(config.validate().is_ok());
}

#[test]
fn two_factor_policy_is_whitelisted() {
    let mut config = test_config();
    for policy in ["off", "admins", "all"] {
        config.auth.two_factor_policy = policy.to_owned();
        assert!(config.validate().is_ok(), "{policy} should be accepted");
    }
    config.auth.two_factor_policy = "admin".to_owned();
    assert!(config.validate().is_err());
}

#[test]
fn redacted_output_hides_secrets() {
    let config = test_config();
    let rendered = serde_json::to_string(&config.redacted()).unwrap();
    assert!(!rendered.contains("blog:blog@"));
    assert!(rendered.contains("***"));
}

#[test]
fn default_blocked_ips_cover_all_anthropic_crawler_prefixes() {
    use std::net::IpAddr;

    let blocked = default_blocked_ips();
    assert_eq!(blocked.len(), ANTHROPIC_CRAWLER_CIDRS.len());
    assert_eq!(blocked.len(), 15);
    assert!(
        blocked
            .iter()
            .any(|net| net.contains(&"216.73.217.129".parse::<IpAddr>().unwrap()))
    );
    assert!(
        blocked
            .iter()
            .any(|net| net.contains(&"153.61.208.200".parse::<IpAddr>().unwrap()))
    );
    assert!(
        blocked
            .iter()
            .any(|net| net.contains(&"34.162.230.222".parse::<IpAddr>().unwrap()))
    );
    assert!(
        !blocked
            .iter()
            .any(|net| net.contains(&"216.73.220.0".parse::<IpAddr>().unwrap()))
    );
}

#[test]
fn parse_ip_or_cidrs_accepts_single_ips_and_cidrs() {
    use std::net::IpAddr;

    let nets = ip_block::parse_ip_or_cidrs(
        "203.0.113.5, 198.51.100.0/24, 2001:db8::1",
        "BLOG_BLOCKED_IPS",
    )
    .unwrap();
    assert_eq!(nets.len(), 3);
    assert!(nets[0].contains(&"203.0.113.5".parse::<IpAddr>().unwrap()));
    assert!(!nets[0].contains(&"203.0.113.6".parse::<IpAddr>().unwrap()));
    assert!(nets[1].contains(&"198.51.100.42".parse::<IpAddr>().unwrap()));
    assert!(nets[2].contains(&"2001:db8::1".parse::<IpAddr>().unwrap()));
    assert!(ip_block::parse_ip_or_cidrs("not-an-ip", "BLOG_BLOCKED_IPS").is_err());
}

fn test_config() -> Config {
    Config {
        app: AppConfig {
            env: Environment::Dev,
            dev_mode: true,
            allow_dev_mode_in_prod: false,
            safe_mode: false,
        },
        http: HttpConfig {
            ci_token_sha256: None,
            ci_reads_per_minute: 1200,
            bind: "127.0.0.1:8080".parse().unwrap(),
            body_limit_bytes: 1024,
            request_timeout_secs: 30,
            shutdown_timeout_secs: 30,
            trusted_proxies: Vec::new(),
            trust_forwarded_headers: false,
            blocked_ips: default_blocked_ips(),
        },
        database: DatabaseConfig {
            url: Secret::new("postgres://blog:blog@127.0.0.1:5432/blog"),
            max_connections: 5,
            min_connections: 1,
            acquire_timeout_secs: 5,
            migrate_on_start: false,
        },
        valkey: ValkeyConfig {
            url: Secret::new("redis://127.0.0.1:6379/0"),
            connections: 1,
            timeout_ms: 1000,
        },
        telemetry: TelemetryConfig {
            log_format: LogFormat::Pretty,
            log_filter: "info".to_owned(),
            metrics_bind: Some("127.0.0.1:9464".parse().unwrap()),
            metrics_token: Some(Secret::new("metrics-secret")),
            metrics_allow_unauthenticated: false,
        },
        auth: AuthConfig {
            jwt_secret: Secret::new("test-secret-that-is-long-enough-32b"),
            jwt_issuer: "blog-backend".to_owned(),
            jwt_audience: "blog-frontend".to_owned(),
            access_ttl_secs: 900,
            refresh_ttl_secs: 7 * 24 * 3600,
            password_algorithm: "yescrypt".to_owned(),
            two_factor_policy: "admins".to_owned(),
            email_transport: "log".to_owned(),
            smtp_host: String::new(),
            smtp_port: 1025,
            smtp_username: Secret::new(""),
            smtp_password: Secret::new(""),
            smtp_from: "blog@localhost".to_owned(),
            public_base_url_managed: false,
            public_base_url: "http://127.0.0.1:4321".to_owned(),
            cookie_secure: false,
        },
        bootstrap: BootstrapConfig {
            token_file: PathBuf::from("./run/bootstrap-token"),
            rotate_secs: 300,
            log_token: true,
        },
        eol: EolConfig {
            pushgateway_url: None,
            pushgateway_token: None,
            monitoring_site: "blog".to_owned(),
            allow_stale_cache: false,
            cache_dir: PathBuf::from("./run/eol-cache"),
            connect_timeout_secs: 3,
            total_timeout_secs: 10,
            max_retries: 2,
            alert_days_before: 30,
            recheck_interval_hours: 1,
            strict_products: Vec::new(),
        },
        ha: HaConfig {
            multi_instance: false,
            storage_backend: StorageBackend::Local,
        },
    }
}
