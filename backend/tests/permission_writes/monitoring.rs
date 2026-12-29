use super::*;

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn application_port_never_serves_metrics(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, _) = test_app(&db, root).await;
    let response = app
        .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn legacy_eol_is_archived_but_other_alerts_still_work(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, auth) = test_app(&db, root).await;
    let session = auth.issue_session(root, None, None).await.unwrap();
    let old: i64 = sqlx::query_scalar(
        "INSERT INTO alerts (kind, severity, subject, message, details)
        VALUES ('eol','critical','archived','retired','{}') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let live: i64 = sqlx::query_scalar(
        "INSERT INTO alerts (kind, severity, subject, message, details)
        VALUES ('security','warning','other','notice','{}') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let (status, list) = request(
        &app,
        &session,
        Method::GET,
        "/api/v1/alerts?resolved=false",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["id"], live);
    for (id, expected) in [(old, StatusCode::NOT_FOUND), (live, StatusCode::OK)] {
        let (status, _) = request(
            &app,
            &session,
            Method::PATCH,
            &format!("/api/v1/alerts/{id}"),
            json!({"acknowledged":true}),
        )
        .await;
        assert_eq!(status, expected);
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM alerts WHERE kind='eol' AND acknowledged_at IS NULL"
        )
        .fetch_one(&db)
        .await
        .unwrap(),
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn metrics_use_route_templates_and_record_security_failures(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let token = Uuid::new_v4().simple().to_string().repeat(2);
    let (app, _) = app_with_ci(&db, root, true, Some((&token, 1))).await;
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new()
        .set_buckets(&[0.1, 1.0])
        .unwrap()
        .build_recorder();
    let _guard = metrics::set_default_local_recorder(&recorder);
    let path = "/api/v1/articles/test-private-slug?key=test-private-query";
    for status in [StatusCode::NOT_FOUND, StatusCode::TOO_MANY_REQUESTS] {
        let request = Request::get(path)
            .header("x-blog-ci-token", &token)
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
    }
    let request = Request::builder()
        .method("PRIVATE-VERB")
        .uri("/test-private-resource")
        .body(Body::empty())
        .unwrap();
    let _response = app.clone().oneshot(request).await.unwrap();
    let request = Request::post("/api/v1/auth/sessions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"username":"!","password":"test-private-password"}).to_string(),
        ))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let mut conn = db.acquire().await.unwrap();
    assert!(
        blog_backend::repo::audit::append(
            &mut conn,
            blog_backend::repo::audit::AuditEntry::new("test", "test").ip("invalid")
        )
        .await
        .is_err()
    );
    let body = recorder.handle().render();
    for expected in [
        "blog_http_requests_total",
        "route=\"/api/v1/articles/{key}\"",
        "route=\"unmatched\"",
        "method=\"OTHER\"",
        "status=\"429\"",
        "blog_http_request_duration_seconds_bucket",
        "blog_http_requests_in_flight 0",
        "blog_rate_limit_rejections_total{bucket=\"ci-read\"} 1",
        "blog_auth_failures_total",
        "blog_audit_write_failures_total 1",
    ] {
        assert!(body.contains(expected), "missing {expected}: {body}");
    }
    for secret in ["test-private", "PRIVATE-VERB", &token[..16]] {
        assert!(!body.contains(secret));
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn initialized_site_never_restarts_bootstrap_token_rotation(db: PgPool) {
    let root = seed_user(&db, "initialized", "root").await;
    let (_, auth) = test_app(&db, root).await;
    assert!(auth.start_bootstrap_rotation().await.unwrap().is_none());
}
