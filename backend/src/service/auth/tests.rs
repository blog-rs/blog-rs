use super::login::LoginAttemptKeys;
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
async fn attempt_limit_applies_to_each_key_after_ten_failures() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = test_service(Arc::clone(&kv));
    let key = "auth:fail:alice:src:203.0.113.7";
    kv.incr_by(key, 9, LOGIN_WINDOW).await.unwrap();
    auth.check_attempt_limit(key, 10).await.unwrap();

    kv.incr_by(key, 1, LOGIN_WINDOW).await.unwrap();
    assert!(matches!(
        auth.login(
            "alice",
            "unused",
            Some("203.0.113.7".to_owned()),
            None,
            "off"
        )
        .await,
        Err(AuthError::RateLimited)
    ));
    auth.check_attempt_limit("auth:fail:bob", 10).await.unwrap();
    auth.check_attempt_limit("bootstrap:invalid:unknown", 10)
        .await
        .unwrap();
}

/// 账号级上限故意比「账号 + 来源」级宽松：否则知道用户名就能把对方锁死。
#[tokio::test]
async fn one_source_cannot_lock_an_account_but_still_gets_throttled() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = test_service(Arc::clone(&kv));
    let attacker = LoginAttemptKeys::new("alice", Some("203.0.113.7"));
    let victim = LoginAttemptKeys::new("alice", Some("198.51.100.9"));

    // 一个来源打满 10 次：它自己被 429，账号级计数远未到上限。
    kv.incr_by(
        attacker.source.as_deref().unwrap(),
        LOGIN_FAILURES_PER_SOURCE,
        LOGIN_WINDOW,
    )
    .await
    .unwrap();
    assert!(matches!(
        auth.check_login_limits(&attacker).await,
        Err(AuthError::RateLimited)
    ));
    // 同一个账号换一个来源（哪怕是受害者本人）仍然可以登录。
    auth.check_login_limits(&victim).await.unwrap();
    // 没有任何来源信息时只看账号级。
    auth.check_login_limits(&LoginAttemptKeys::new("alice", None))
        .await
        .unwrap();

    // 每次失败同时写两级计数。
    victim.record_failure(kv.as_ref()).await.unwrap();
    assert_eq!(kv.get(&victim.account).await.unwrap().as_deref(), Some("1"));
    assert_eq!(
        kv.get(victim.source.as_deref().unwrap())
            .await
            .unwrap()
            .as_deref(),
        Some("1")
    );
    // 登录成功后两级一起清零，不会留下「换个 IP 就再试一次」的窗口。
    victim.clear(kv.as_ref()).await.unwrap();
    assert_eq!(kv.get(&victim.account).await.unwrap(), None);
    assert_eq!(
        kv.get(victim.source.as_deref().unwrap()).await.unwrap(),
        None
    );
}

/// 换 IP 也没用：账号级计数到上限后任何来源都被拒。
#[tokio::test]
async fn account_wide_limit_stops_rotating_sources() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = test_service(Arc::clone(&kv));
    kv.incr_by("auth:fail:alice", LOGIN_FAILURES_PER_ACCOUNT, LOGIN_WINDOW)
        .await
        .unwrap();
    for ip in ["203.0.113.7", "198.51.100.9", "192.0.2.1"] {
        assert!(matches!(
            auth.login("alice", "unused", Some(ip.to_owned()), None, "off")
                .await,
            Err(AuthError::RateLimited)
        ));
    }
}

/// 超长密码在哈希之前就被拒绝，且不泄露账号是否存在。
#[tokio::test]
async fn oversized_passwords_are_rejected_without_hashing() {
    let kv: Arc<dyn KvStore> = Arc::new(crate::kv::MemoryKv::new());
    let auth = test_service(kv);
    let long = "a".repeat(MAX_PASSWORD_BYTES + 1);
    assert!(
        !auth
            .verify_password(&long, crate::service::auth::login::DUMMY_HASH)
            .await
            .unwrap()
    );
    assert!(
        !auth
            .verify_password("short", crate::service::auth::login::DUMMY_HASH)
            .await
            .unwrap(),
        "占位哈希不该匹配任何密码"
    );
    // 恰好等于上限的密码仍要交给哈希校验（这里只是确认它不会命中占位哈希）。
    assert!(
        !auth
            .verify_password(
                &"a".repeat(MAX_PASSWORD_BYTES),
                crate::service::auth::login::DUMMY_HASH,
            )
            .await
            .unwrap()
    );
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
