use super::*;

async fn hit(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    user: Option<&LoginSuccess>,
) -> StatusCode {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        req = req.header("x-blog-ci-token", token);
    }
    if let Some(session) = user {
        req = req.header(
            header::COOKIE,
            format!(
                "{}={}",
                CookieKind::AccessToken.name(false),
                session.access_token
            ),
        );
    }
    let result = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    if result.status() == StatusCode::TOO_MANY_REQUESTS {
        assert_eq!(result.headers()[header::RETRY_AFTER], "60");
    }
    result.status()
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn writes_stop_at_the_visitor_limit_without_poisoning_the_next_test(db: PgPool) {
    let owner = seed_user(&db, "owner", "root").await;
    let (first, auth) = test_app(&db, owner).await;
    let (second, _) = test_app(&db, owner).await;
    let session = auth.issue_session(owner, None, None).await.unwrap();
    let url = "/api/v1/articles/not-here";
    for _ in 0..60 {
        assert_ne!(
            hit(&first, Method::DELETE, url, None, Some(&session)).await,
            StatusCode::TOO_MANY_REQUESTS
        );
    }
    assert_eq!(
        hit(&first, Method::DELETE, url, None, Some(&session)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_ne!(
        hit(&second, Method::DELETE, url, None, Some(&session)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn build_token_has_a_shared_finite_quota_for_anonymous_content_only(db: PgPool) {
    let owner = seed_user(&db, "owner", "root").await;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let (first, auth) = app_with_ci(&db, owner, true, Some((&token, 2))).await;
    let (second, _) = app_with_ci(&db, owner, true, Some((&token, 2))).await;
    let session = auth.issue_session(owner, None, None).await.unwrap();
    sqlx::query(
        "INSERT INTO articles (slug,title,author_id,status) VALUES ('hidden','Hidden',$1,'draft')",
    )
    .bind(owner)
    .execute(&db)
    .await
    .unwrap();
    let url = "/api/v1/articles";
    let cred = Some(token.as_str());
    assert_eq!(
        hit(&first, Method::GET, url, Some(&"b".repeat(64)), None).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        hit(&first, Method::GET, url, cred, Some(&session)).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        hit(&first, Method::POST, url, cred, None).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        hit(&first, Method::POST, "/api/v1/auth/sessions", cred, None).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        hit(&first, Method::GET, "/api/v1/articles/hidden", cred, None).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        hit(&second, Method::GET, url, cred, None).await,
        StatusCode::OK
    );
    assert_eq!(
        hit(&first, Method::GET, url, cred, None).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        hit(&first, Method::GET, url, None, None).await,
        StatusCode::OK
    );
    assert_eq!(
        hit(&second, Method::GET, url, None, Some(&session)).await,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn a_full_public_read_budget_blocks_root_but_not_the_build(db: PgPool) {
    let owner = seed_user(&db, "owner", "root").await;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let (app, auth) = app_with_ci(&db, owner, true, Some((&token, 2))).await;
    let session = auth.issue_session(owner, None, None).await.unwrap();
    let url = "/api/v1/articles?page_size=1&status=published";
    for _ in 0..239 {
        assert_eq!(
            hit(&app, Method::GET, url, None, None).await,
            StatusCode::OK
        );
    }
    assert_eq!(
        hit(&app, Method::GET, url, None, Some(&session)).await,
        StatusCode::OK
    );
    for user in [None, Some(&session)] {
        assert_eq!(
            hit(&app, Method::GET, url, None, user).await,
            StatusCode::TOO_MANY_REQUESTS
        );
    }
    assert_eq!(
        hit(&app, Method::GET, url, Some(&token), None).await,
        StatusCode::OK
    );
    assert_eq!(
        hit(&app, Method::HEAD, url, None, None).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}
