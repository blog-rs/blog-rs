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
