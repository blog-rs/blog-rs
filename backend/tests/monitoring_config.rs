//! Misconfigured monitoring must fail validation before connecting to dependencies.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

fn check(settings: &[(&str, &str)], key: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_blog-backend"))
        .current_dir(std::env::temp_dir())
        .env_clear()
        .env("BLOG_ENV", "dev")
        .env(
            "BLOG_JWT_SECRET",
            "integration-only-test-configuration-1234",
        )
        .env("BLOG_DATABASE_URL", "invalid")
        .envs(settings.iter().copied())
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{key}: {error}");
    assert!(error.contains(key), "{key}: {error}");
    assert!(!error.contains("private-example"));
}

#[test]
fn rejects_implicit_remote_access_and_malformed_addresses() {
    for value in [
        "0.0.0.0:9464",
        "[::]:9999",
        "not-an-address",
        "127.0.0.1:8080",
    ] {
        check(&[("BLOG_METRICS_BIND", value)], "BLOG_METRICS_BIND");
    }
}

#[test]
fn rejects_unsafe_push_targets_and_groups() {
    for url in [
        "http://private-example@localhost",
        "https://example.com/metrics",
        "https://example.com/?secret=private-example",
        "file:///private-example",
    ] {
        check(
            &[("BLOG_EOL_PUSHGATEWAY_URL", url)],
            "BLOG_EOL_PUSHGATEWAY_URL",
        );
    }
    check(
        &[
            ("BLOG_EOL_PUSHGATEWAY_URL", "http://pushgateway:9091"),
            ("BLOG_EOL_PUSHGATEWAY_TOKEN", "private-example"),
        ],
        "BLOG_EOL_PUSHGATEWAY_TOKEN",
    );
    check(
        &[
            ("BLOG_EOL_PUSHGATEWAY_URL", "http://pushgateway:9091"),
            ("BLOG_MONITORING_SITE", "../hidden"),
        ],
        "BLOG_MONITORING_SITE",
    );
}
