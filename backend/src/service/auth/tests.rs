use super::*;

fn test_service(kv: Arc<dyn KvStore>) -> AuthService {
    let db = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused:unused@localhost/unused")
        .unwrap();
    AuthService::new(
        Repo::new(db),
        Arc::clone(&kv),
        crate::auth::password::build_hasher(crate::auth::password::Algorithm::Yescrypt),
        TokenIssuer::new(
            &[11; 32],
            Duration::from_secs(60),
            "test".to_owned(),
            "test".to_owned(),
        )
        .unwrap(),
        RefreshTokenStore::new(kv, Duration::from_secs(60)),
        Arc::new(BootstrapTokenStore::new(
            "unused".into(),
            Duration::from_secs(60),
            false,
        )),
    )
}

#[tokio::test]
async fn failed_attempt_limit_applies_to_each_key_after_ten_failures() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = test_service(Arc::clone(&kv));
    let key = "auth:fail:alice";
    kv.incr_by(key, 9, LOGIN_WINDOW).await.unwrap();
    auth.check_attempt_limit(key).await.unwrap();

    kv.incr_by(key, 1, LOGIN_WINDOW).await.unwrap();
    assert!(matches!(
        auth.login("alice", "unused", None, None, "off").await,
        Err(AuthError::RateLimited)
    ));
    auth.check_attempt_limit("auth:fail:bob").await.unwrap();
    auth.check_attempt_limit("bootstrap:invalid:unknown")
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL"]
async fn setup_replays_only_exact_keyed_request_after_disabling_token(db: sqlx::PgPool) {
    let path = std::env::temp_dir().join(format!("blog-idempotent-setup-{}", Uuid::new_v4()));
    let bootstrap = Arc::new(BootstrapTokenStore::new(
        path.clone(),
        Duration::from_secs(60),
        false,
    ));
    let token = bootstrap.rotate().unwrap();
    let service = AuthService {
        repo: Repo::new(db.clone()),
        bootstrap,
        ..test_service(Arc::new(crate::kv::MemoryKv::new()))
    };
    let input = || SetupInput {
        token: &token,
        username: "setup-root",
        email: "setup-root@example.test",
        password: "a scratch test credential",
    };
    let request =
        repo::idempotency::Request::new("setup".to_owned(), "one".to_owned(), b"same body");
    let (first, second) = tokio::join!(
        service.setup(input(), Some(&request), None, None),
        service.setup(input(), Some(&request), None, None),
    );
    let first = first.unwrap();
    assert_eq!(first.user_id, second.unwrap().user_id);
    assert!(!path.exists());
    assert!(!service.bootstrap.verify(&token));

    let changed =
        repo::idempotency::Request::new("setup".to_owned(), "one".to_owned(), b"changed body");
    assert!(matches!(
        service.setup(input(), Some(&changed), None, None).await,
        Err(AuthError::AlreadyInitialised)
    ));
    assert!(matches!(
        service.setup(input(), None, None, None).await,
        Err(AuthError::AlreadyInitialised)
    ));
    let roots: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE group_key = 'root'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(roots, 1);
    let response: serde_json::Value =
        sqlx::query_scalar("SELECT response FROM post_idempotency WHERE scope = 'setup'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(response.as_object().unwrap().len(), 3);
    assert_eq!(
        response["user_id"].as_str().unwrap(),
        first.user_id.to_string()
    );
}

#[tokio::test]
async fn concurrent_challenge_requests_have_five_attempts_and_one_consumer() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = Arc::new(test_service(Arc::clone(&kv)));
    let user_id = Uuid::new_v4();
    kv.set_ex(
        &challenge_key("pending"),
        &user_id.to_string(),
        CHALLENGE_TTL,
    )
    .await
    .unwrap();
    let mut attempts = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let auth = Arc::clone(&auth);
        attempts.spawn(async move { auth.pending_challenge("pending", true).await });
    }
    let mut accepted = 0;
    while let Some(result) = attempts.join_next().await {
        match result.unwrap() {
            Ok(id) => {
                assert_eq!(id, user_id);
                accepted += 1;
            }
            Err(error) => assert!(matches!(error, AuthError::ChallengeExpired)),
        }
    }
    assert_eq!(accepted, 5);
    assert!(matches!(
        auth.pending_challenge("pending", false).await,
        Err(AuthError::ChallengeExpired)
    ));
    let (first, second) = tokio::join!(
        auth.consume_challenge("pending"),
        auth.consume_challenge("pending")
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
}

#[tokio::test]
async fn logout_revokes_csrf_for_the_access_id_and_refresh_for_the_refresh_id() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = test_service(kv);
    let user = Uuid::new_v4().to_string();
    let refresh = auth.refresh.issue(&user, 0).await.unwrap();
    let csrf = auth.issue_csrf(&user, "access-jti").await.unwrap();
    let other_csrf = auth.issue_csrf(&user, "other-jti").await.unwrap();
    assert!(auth.verify_csrf(&user, "access-jti", &csrf).await.unwrap());
    auth.logout(&user, "access-jti", Some(&refresh.token_id))
        .await
        .unwrap();
    assert!(
        auth.lookup_session_user(&refresh.token_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(!auth.verify_csrf(&user, "access-jti", &csrf).await.unwrap());
    assert!(
        auth.verify_csrf(&user, "other-jti", &other_csrf)
            .await
            .unwrap()
    );
}

#[test]
fn repo_conflict_maps_to_auth_conflict_not_internal() {
    // 唯一约束冲突要变成"用户名已占用"，而不是 500
    let conflict = AuthError::from(RepoError::Conflict("users_username_unique".to_owned()));
    assert!(matches!(conflict, AuthError::Conflict));

    // 其他数据库错误才是内部错误
    let internal = AuthError::from(RepoError::Database(sqlx::Error::RowNotFound));
    assert!(matches!(internal, AuthError::Internal(_)));
}
