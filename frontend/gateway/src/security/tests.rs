use super::*;
use http::{HeaderValue, Method, StatusCode};

#[test]
fn blocks_scanners_and_ai_scrapers_but_allows_search_engines() {
    let policy = SecurityPolicy::default();
    for bad in [
        "sqlmap/1.7",
        "Mozilla/5.0 (compatible; GPTBot/1.0)",
        "Scrapy/2.11.0",
        "Mozilla/5.0 (compatible; Bytespider)",
        "Nuclei - Open-source project",
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, HeaderValue::from_str(bad).unwrap());
        assert!(
            policy.is_blocked_user_agent(&Method::GET, "/", &headers),
            "should block {bad}"
        );
    }
    // 冒充搜索引擎不能绕过黑名单。
    for spoofed in [
        "sqlmap/1.7 (compatible; Googlebot/2.1)",
        "Googlebot/2.1 Scrapy/2.11",
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, HeaderValue::from_str(spoofed).unwrap());
        assert!(
            policy.is_blocked_user_agent(&Method::GET, "/", &headers),
            "should block {spoofed}"
        );
    }
    for good in [
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
        "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) AppleWebKit/605.1.15",
        "Wget/1.21",
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, HeaderValue::from_str(good).unwrap());
        assert!(
            !policy.is_blocked_user_agent(&Method::GET, "/", &headers),
            "should allow {good}"
        );
    }
}

#[test]
fn anthropic_bots_can_only_read_robots_txt() {
    let policy = SecurityPolicy::default();
    let mut headers = HeaderMap::new();
    for bot in [
        "ClaudeBot",
        "Claude-User",
        "CLAUDE-SearchBot",
        "Claude-Web",
        "anthropic-ai",
    ] {
        let ua = format!("Mozilla/5.0 (compatible; {bot}/1.0; Googlebot/2.1)");
        headers.insert(header::USER_AGENT, HeaderValue::from_str(&ua).unwrap());
        for path in ["/", "/api/v1/articles", "/rss.xml", "/robots.txt/"] {
            assert!(
                policy.is_blocked_user_agent(&Method::GET, path, &headers),
                "{bot} {path}"
            );
        }
        for method in [Method::GET, Method::HEAD] {
            assert!(!policy.is_blocked_user_agent(&method, "/robots.txt", &headers));
        }
        assert!(policy.is_blocked_user_agent(&Method::POST, "/robots.txt", &headers));
    }
    headers.insert(
        header::USER_AGENT,
        HeaderValue::from_static("sqlmap ClaudeBot"),
    );
    assert!(policy.is_blocked_user_agent(&Method::GET, "/robots.txt", &headers));
}

#[test]
fn enforces_hotlink_protection_on_media_and_assets() {
    let mut policy = SecurityPolicy::default();
    policy.allowed_referers.push("cdn.blog.test".into());

    // Same-origin referer allowed
    let mut same = HeaderMap::new();
    same.insert(header::HOST, HeaderValue::from_static("blog.test"));
    same.insert(
        header::REFERER,
        HeaderValue::from_static("https://blog.test/articles/hello"),
    );
    assert!(policy.check_hotlink("/api/v1/media/123", &same));
    assert!(policy.check_hotlink("/butterfly/alpine-lake.webp", &same));

    // Cross-origin referer blocked
    let mut foreign = HeaderMap::new();
    foreign.insert(header::HOST, HeaderValue::from_static("blog.test"));
    foreign.insert(
        header::REFERER,
        HeaderValue::from_static("https://scraper.evil/page"),
    );
    assert!(!policy.check_hotlink("/api/v1/media/123", &foreign));
    assert!(!policy.check_hotlink("/butterfly/alpine-lake.webp", &foreign));
    // HTML page navigation from external referrer is allowed!
    assert!(policy.check_hotlink("/articles/hello", &foreign));
    // og-default.png stays open for social share cards
    assert!(policy.check_hotlink("/og-default.png", &foreign));

    // Explicit allowlist host works
    let mut allowlisted = HeaderMap::new();
    allowlisted.insert(header::HOST, HeaderValue::from_static("blog.test"));
    allowlisted.insert(
        header::REFERER,
        HeaderValue::from_static("https://cdn.blog.test/post"),
    );
    assert!(policy.check_hotlink("/api/v1/media/123", &allowlisted));

    // Empty referer allowed by default, rejected when disabled
    let empty = HeaderMap::new();
    assert!(policy.check_hotlink("/api/v1/media/123", &empty));
    policy.allow_empty_referer = false;
    assert!(!policy.check_hotlink("/api/v1/media/123", &empty));
}

#[test]
fn blocks_exploit_probes_and_traversals() {
    assert_eq!(
        check_exploit(&Method::TRACE, "/", "/", None),
        Some(StatusCode::METHOD_NOT_ALLOWED)
    );
    assert_eq!(
        check_exploit(&Method::GET, "/../etc/passwd", "/../etc/passwd", None),
        Some(StatusCode::BAD_REQUEST)
    );
    assert_eq!(
        check_exploit(&Method::GET, "/.env", "/.env", None),
        Some(StatusCode::NOT_FOUND)
    );
    assert_eq!(
        check_exploit(&Method::GET, "/wp-login.php", "/wp-login.php", None),
        Some(StatusCode::NOT_FOUND)
    );
    assert_eq!(
        check_exploit(&Method::GET, "/articles/hello", "/articles/hello", None),
        None
    );
}

#[test]
fn rate_limiter_enforces_per_bucket_cap() {
    let limiter = RateLimiter::new();
    assert!(limiter.allow("1.2.3.4", 2));
    assert!(limiter.allow("1.2.3.4", 2));
    assert!(!limiter.allow("1.2.3.4", 2));
    assert!(limiter.allow("5.6.7.8", 2));
}

#[test]
fn default_ip_blacklist_blocks_all_anthropic_claudebot_ranges() {
    let policy = SecurityPolicy::default();
    assert_eq!(
        policy.blocked_ips.len(),
        ip_block::ANTHROPIC_CRAWLER_CIDRS.len()
    );
    assert_eq!(policy.blocked_ips.len(), 15);

    for blocked in [
        "216.73.216.0",
        "216.73.217.129",
        "216.73.219.255",
        "::ffff:216.73.216.10",
        "153.61.208.192",
        "153.61.208.223",
        "34.152.124.140",
        "34.153.21.190",
        "34.162.27.34",
        "34.162.86.102",
        "34.162.90.102",
        "34.162.111.78",
        "34.162.153.71",
        "34.162.191.81",
        "34.162.230.222",
        "34.162.244.71",
        "34.186.252.4",
        "136.79.143.251",
        "136.83.20.215",
    ] {
        let ip: IpAddr = blocked.parse().unwrap();
        assert!(policy.is_blocked_ip(ip), "should block {blocked}");
    }

    for allowed in [
        "216.73.215.255",
        "216.73.220.0",
        "153.61.208.191",
        "153.61.208.224",
        "34.162.230.221",
        "127.0.0.1",
        "::1",
        "198.51.100.7",
        "2001:db8::1",
    ] {
        let ip: IpAddr = allowed.parse().unwrap();
        assert!(!policy.is_blocked_ip(ip), "should allow {allowed}");
    }
}

#[test]
fn cidr_parser_accepts_ipv4_ipv6_and_rejects_invalid() {
    let v4_single = IpCidr::parse("203.0.113.9").unwrap();
    assert!(v4_single.contains("203.0.113.9".parse().unwrap()));
    assert!(!v4_single.contains("203.0.113.10".parse().unwrap()));

    let v6_net = IpCidr::parse("2001:db8::/32").unwrap();
    assert!(v6_net.contains("2001:db8:abcd::1".parse().unwrap()));
    assert!(!v6_net.contains("2001:db9::1".parse().unwrap()));

    assert!(IpCidr::parse("203.0.113.0/33").is_none());
    assert!(IpCidr::parse("2001:db8::/129").is_none());
    assert!(IpCidr::parse("not-an-ip").is_none());
    assert!(ip_block::parse_cidr_list("203.0.113.1, bad-cidr", "TEST").is_err());
}

#[test]
fn trusted_proxy_resolution_walks_xff_only_for_trusted_peers() {
    let mut policy = SecurityPolicy::default();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static("216.73.216.10, 10.0.0.8"),
    );

    // Without trusted proxies, X-Forwarded-For is ignored.
    let direct = policy.client_ip(&headers, "10.0.0.1".parse().unwrap());
    assert_eq!(direct, "10.0.0.1".parse::<IpAddr>().unwrap());

    // With 10.0.0.0/8 trusted, stops at first untrusted hop (ClaudeBot IP).
    policy.trusted_proxies = vec![IpCidr::parse("10.0.0.0/8").unwrap()];
    let resolved = policy.client_ip(&headers, "10.0.0.1".parse().unwrap());
    assert_eq!(resolved, "216.73.216.10".parse::<IpAddr>().unwrap());
    assert!(policy.is_blocked_ip(resolved));

    // Untrusted peer cannot spoof X-Forwarded-For.
    let untrusted = policy.client_ip(&headers, "198.51.100.20".parse().unwrap());
    assert_eq!(untrusted, "198.51.100.20".parse::<IpAddr>().unwrap());
    assert!(!policy.is_blocked_ip(untrusted));
}
