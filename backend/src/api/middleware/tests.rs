use super::{
    exploit_guard, extract_origin, has_traversal_or_control, is_exploit_probe_path,
    is_public_seo_feed, security_headers,
};
use axum::extract::Request;
use axum::http::{Method, header};

#[test]
fn exploit_guard_detects_traversal_and_probes() {
    assert!(has_traversal_or_control("/api/v1/../etc/passwd", None));
    assert!(has_traversal_or_control("/api/v1/%2e%2e/secret", None));
    assert!(has_traversal_or_control("/api/v1/articles%00", None));
    assert!(has_traversal_or_control("/api/v1/articles", Some("a=1%00")));
    assert!(!has_traversal_or_control(
        "/api/v1/articles/rust-1.99",
        Some("page_size=20")
    ));

    for probe in [
        "/.env",
        "/.git/config",
        "/wp-login.php",
        "/phpmyadmin/index.php",
        "/api/v1/test.php",
        "/backup.sql",
        "/app.js.map",
        "/actuator/env",
        "/server-status",
    ] {
        assert!(is_exploit_probe_path(probe), "should block {probe}");
    }
    for legitimate in [
        "/api/v1/articles",
        "/api/v1/setup",
        "/robots.txt",
        "/rss.xml",
        "/sitemap-0.xml",
    ] {
        assert!(
            !is_exploit_probe_path(legitimate),
            "should allow {legitimate}"
        );
    }
}

#[test]
fn extracts_normalized_origins() {
    assert_eq!(
        extract_origin("HTTPS://Blog.Example.ORG:8443/articles/1?x=1"),
        Some("https://blog.example.org:8443".to_owned())
    );
    assert_eq!(
        extract_origin("http://localhost:4321"),
        Some("http://localhost:4321".to_owned())
    );
    assert_eq!(extract_origin("javascript:alert(1)"), None);
    assert_eq!(extract_origin("https://user:pass@evil.example"), None);
}

#[test]
fn seo_feed_detection_matches_only_feeds_and_sitemaps() {
    assert!(is_public_seo_feed("/rss.xml"));
    assert!(is_public_seo_feed("/en/rss.xml"));
    assert!(is_public_seo_feed("/sitemap-index.xml"));
    assert!(is_public_seo_feed("/sitemap-0.xml"));
    assert!(!is_public_seo_feed("/api/v1/articles"));
    assert!(!is_public_seo_feed("/robots.txt"));
    assert!(!is_public_seo_feed("/openapi.json"));
}

#[tokio::test]
async fn direct_backend_blocks_anthropic_bots_except_for_robots_txt() {
    use axum::{Router, body::Body, http::StatusCode, middleware, routing::get};
    use tower::ServiceExt as _;

    let app = Router::new()
        .route("/rss.xml", get(|| async { "<rss/>" }))
        .route("/robots.txt", get(crate::api::handlers::health::robots_txt))
        .layer(middleware::from_fn(exploit_guard));
    for bot in [
        "ClaudeBot",
        "Claude-User",
        "Claude-SearchBot",
        "Claude-Web",
        "anthropic-ai",
    ] {
        for (path, status) in [
            ("/robots.txt", StatusCode::OK),
            ("/rss.xml", StatusCode::FORBIDDEN),
        ] {
            let request = Request::builder()
                .uri(path)
                .header(header::USER_AGENT, format!("Mozilla/5.0 ({bot}/1.0)"))
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{bot} {path}");
        }
    }
}

#[tokio::test]
async fn middleware_enforces_security_headers_anti_indexing_and_exploit_guard() {
    use axum::{Router, body::Body, http::StatusCode, middleware, routing::get};
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;

    let app = Router::new()
        .route("/api/v1/articles", get(|| async { "ok" }))
        .route("/api/v1/users/me", get(|| async { "me" }))
        .route("/rss.xml", get(|| async { "<rss/>" }))
        .route("/robots.txt", get(crate::api::handlers::health::robots_txt))
        .layer(middleware::from_fn(exploit_guard))
        .layer(middleware::from_fn(security_headers));

    // 1. API responses carry X-Robots-Tag noindex and full security headers.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/articles")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("x-robots-tag")
            .and_then(|v| v.to_str().ok()),
        Some("noindex, nofollow, noarchive, nosnippet, noimageindex")
    );
    assert_eq!(
        res.headers()
            .get("cross-origin-resource-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );
    assert!(res.headers().contains_key("permissions-policy"));
    assert!(res.headers().contains_key(header::CONTENT_SECURITY_POLICY));

    // 2. Private endpoints get Cache-Control: no-store, private.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/users/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store, private")
    );

    // 3. Public RSS feed does NOT carry noindex X-Robots-Tag.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/rss.xml")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().get("x-robots-tag").is_none());

    // 4. Backend /robots.txt disallows all crawlers.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/robots.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().get("x-robots-tag").is_some());
    let body = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), b"User-agent: *\nDisallow: /\n");

    // 5. Exploit probes and traversal are rejected before reaching handlers.
    let res = app
        .clone()
        .oneshot(Request::builder().uri("/.env").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/../etc/passwd")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = app
        .oneshot(
            Request::builder()
                .method(Method::TRACE)
                .uri("/api/v1/articles")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
}
