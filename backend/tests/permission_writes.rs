//! HTTP authorization and audit rollback against PostgreSQL and Valkey.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use blog_backend::{
    api::{AppState, cookies::CookieKind, router},
    auth::{
        bootstrap::BootstrapTokenStore, password, session::RefreshTokenStore, token::TokenIssuer,
    },
    config::Config,
    kv::{KvStore, RedisKv},
    repo::Repo,
    service::auth::{AuthService, LoginOutcome, LoginSuccess},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn seed_user(db: &PgPool, name: &str, group: &str) -> Uuid {
    let is_admin = matches!(group, "root" | "superadmin" | "admin");
    let permissions = match group {
        "root" | "superadmin" | "admin" => json!({
            "post": {"own": "F", "other": "F"},
            "comment": {"own": "F", "other": "F"},
        }),
        "author" => json!({
            "post": {"own": "F", "other": "1"},
            "comment": {"own": "F", "other": "1"},
        }),
        "member" => json!({
            "post": {"own": "1", "other": "1"},
            "comment": {"own": "3", "other": "1"},
        }),
        _ => json!({
            "post": {"own": "1", "other": "1"},
            "comment": {"own": "1", "other": "1"},
        }),
    };
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (username, email, password_hash, display_name, group_key, email_verified_at, is_admin)
         VALUES ($1, $2, $3, $1, $4, now(), $5) RETURNING id",
    )
    .bind(name)
    .bind(format!("{name}@example.test"))
    .bind("unused-password-fixture")
    .bind(group)
    .bind(is_admin)
    .fetch_one(db)
    .await
    .expect("seed user");
    sqlx::query("INSERT INTO user_permissions (user_id, permissions) VALUES ($1, $2)")
        .bind(id)
        .bind(permissions)
        .execute(db)
        .await
        .expect("seed permissions");
    id
}

async fn request(
    app: &Router,
    session: &LoginSuccess,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let (status, _, body) = request_with_cookies(app, session, method, path, body).await;
    (status, body)
}

async fn request_with_cookies(
    app: &Router,
    session: &LoginSuccess,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Vec<String>, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            header::COOKIE,
            format!(
                "{}={}; {}={}",
                CookieKind::AccessToken.name(false),
                session.access_token,
                CookieKind::CsrfToken.name(false),
                session.csrf_token,
            ),
        )
        .header("X-CSRF-Token", &session.csrf_token)
        .header("X-Timezone", "Asia/Shanghai")
        .header("Idempotency-Key", "integration-operation")
        .body(Body::from(body.to_string()))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("response body")
        .to_bytes();
    // 422 的 JSON 解析失败由 axum 直接返回纯文本；其余响应应为 JSON。
    let parsed = serde_json::from_slice(&body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));
    (status, cookies, parsed)
}

async fn test_app(db: &PgPool, root: Uuid) -> (Router, Arc<AuthService>) {
    configured_app(db, root, true).await
}

async fn configured_app(db: &PgPool, root: Uuid, dev: bool) -> (Router, Arc<AuthService>) {
    app_with_ci(db, root, dev, None).await
}

async fn app_with_ci(
    db: &PgPool,
    root: Uuid,
    dev: bool,
    ci: Option<(&str, u32)>,
) -> (Router, Arc<AuthService>) {
    sqlx::query(
        "UPDATE bootstrap_state SET setup_completed = true, completed_at = now(), completed_by = $1",
    )
    .bind(root)
    .execute(db)
    .await
    .expect("bootstrap status");

    let mut config = Config::load().expect("test configuration");
    config.app.dev_mode = dev;
    config.http.ci_token_sha256 = ci.map(|(token, _)| {
        blog_backend::config::Secret::new(blog_backend::repo::factors::sha256_hex(token))
    });
    config.http.ci_reads_per_minute = ci.map_or(1200, |(_, limit)| limit);
    // 显式固定，不依赖运行测试时环境里是否设了 BLOG_COOKIE_SECURE：
    // Cookie 名是否带前缀完全由它决定（见 `api::cookies`）。
    config.auth.cookie_secure = !dev;
    config.auth.public_base_url_managed = true;
    config.auth.public_base_url = "https://blog.test".to_owned();
    config.auth.two_factor_policy = "off".to_owned();
    let client =
        redis::Client::open(std::env::var("BLOG_TEST_VALKEY_URL").expect("BLOG_TEST_VALKEY_URL"))
            .expect("Valkey config");
    let valkey = redis::aio::ConnectionManager::new(client)
        .await
        .expect("Valkey");
    let kv: Arc<dyn KvStore> = Arc::new(RedisKv::new(valkey.clone()));
    let bootstrap = Arc::new(BootstrapTokenStore::new(
        std::env::temp_dir().join(format!("blog-permission-test-{}", Uuid::new_v4())),
        Duration::from_secs(60),
        false,
    ));
    let auth = Arc::new(AuthService::new(
        Repo::new(db.clone()),
        kv.clone(),
        password::build_hasher(password::Algorithm::Yescrypt),
        TokenIssuer::new(
            b"security-test-signing-key-at-least-32-bytes",
            Duration::from_secs(300),
            "test-issuer",
            "test-audience",
        )
        .expect("test signing configuration"),
        RefreshTokenStore::new(kv, Duration::from_secs(600)),
        bootstrap.clone(),
    ));
    let prometheus = metrics_exporter_prometheus::PrometheusBuilder::new()
        .build_recorder()
        .handle();
    let app = router::build(AppState::new(
        config,
        db.clone(),
        valkey,
        prometheus,
        bootstrap,
        auth.clone(),
    ));
    // Without a peer every test would consume the same "unknown" IP budget.
    let mut address = *Uuid::new_v4().as_bytes();
    address[0] = 0xfd;
    let peer = std::net::SocketAddr::from((address, 43210));
    (
        app.layer(axum::Extension(axum::extract::ConnectInfo(peer))),
        auth,
    )
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey; use make test-integration"]
async fn permission_changes_require_delegation_and_commit_with_audit(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let admin = seed_user(&db, "testadmin", "admin").await;
    let target = seed_user(&db, "testauthor", "author").await;
    let (app, auth) = test_app(&db, root).await;
    let admin_session = auth
        .issue_session(admin, None, None)
        .await
        .expect("administrator session");
    let author_session = auth
        .issue_session(target, None, None)
        .await
        .expect("author session");
    let article = json!({
        "title": "Permission test article",
        "slug": "permission-test-article",
        "content_md": "Article content.",
        "require_comment_approval": "on",
    });
    let (status, created) = request(
        &app,
        &author_session,
        Method::POST,
        "/api/v1/articles",
        article.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, replayed) = request(
        &app,
        &author_session,
        Method::POST,
        "/api/v1/articles",
        article.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replayed, created);
    let mut different_article = article.clone();
    different_article["title"] = json!("A different article");
    let (status, _) = request(
        &app,
        &author_session,
        Method::POST,
        "/api/v1/articles",
        different_article,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let article_id = created["data"]["id"].as_str().expect("article id");
    assert_eq!(created["data"]["timezone"], "Asia/Shanghai");
    assert!(
        created["data"]["created_at_local"]
            .as_str()
            .expect("local creation date")
            .ends_with("+08:00")
    );
    let article_path = "/api/v1/articles/permission-test-article";
    let (status, details) = request(
        &app,
        &author_session,
        Method::GET,
        article_path,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(details["data"]["can_edit"], true);
    let (status, _) = request(
        &app,
        &admin_session,
        Method::POST,
        &format!("{article_path}/comments"),
        json!({"content_md": "draft comment"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, edited) = request(
        &app,
        &author_session,
        Method::PATCH,
        article_path,
        json!({"title":"Only the title"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["data"]["title"], "Only the title");
    assert_eq!(edited["data"]["content_md"], article["content_md"]);
    assert_eq!(edited["data"]["require_comment_approval"], "required");
    let (status, _) = request(&app, &author_session, Method::PATCH, article_path, article).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &format!("/api/v1/articles/{article_id}/status"),
        json!({"status": "published"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for key in ["permission-test-article", article_id] {
        let (status, view) = request(
            &app,
            &admin_session,
            Method::POST,
            &format!("/api/v1/articles/{key}/views"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(view["data"]["view_count"], 1);
    }
    let comments_path = format!("{article_path}/comments");
    let (status, author_comment) = request(
        &app,
        &author_session,
        Method::POST,
        &comments_path,
        json!({"content_md": "`ordinary comment`"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{author_comment}");
    assert_eq!(author_comment["data"]["status"], "pending");
    let (status, replayed) = request(
        &app,
        &author_session,
        Method::POST,
        &comments_path,
        json!({"content_md": "`ordinary comment`"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replayed, author_comment);
    let (status, admin_comment) = request(
        &app,
        &admin_session,
        Method::POST,
        &comments_path,
        json!({"content_md": "`moderator comment`"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{admin_comment}");
    assert_eq!(admin_comment["data"]["status"], "visible");
    let (status, logs) = request(
        &app,
        &admin_session,
        Method::GET,
        &format!("/api/v1/audit-logs?action=comment.created&actor_id={admin}&target_type=comment"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(logs["data"].as_array().unwrap().len(), 1);
    assert_eq!(logs["data"][0]["target_id"], admin_comment["data"]["id"]);
    assert!(logs["data"][0]["request_id"].is_string());

    let group_path = format!("/api/v1/users/{target}/group");
    let permissions_path = format!("/api/v1/users/{target}/permissions");
    let admin_path = format!("/api/v1/users/{target}/admin");

    // 非管理员不能访问用户管理。
    let (status, _) = request(
        &app,
        &author_session,
        Method::GET,
        "/api/v1/users",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 管理员把目标用户降为只读：创建文章被拒。
    let readonly = json!({
        "permissions": {
            "post": {"own": "1", "other": "1"},
            "comment": {"own": "1", "other": "1"},
        }
    });
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &permissions_path,
        readonly.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        &app,
        &author_session,
        Method::POST,
        "/api/v1/articles",
        json!({
            "title": "Blocked article",
            "slug": "blocked-article",
            "content_md": "nope",
            "require_comment_approval": "inherit",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 非法掩码被 422 拒绝。
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &permissions_path,
        json!({
            "permissions": {
                "post": {"own": "10", "other": "1"},
                "comment": {"own": "1", "other": "1"},
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // /users/me 返回新矩阵。
    let (status, profile) = request(
        &app,
        &author_session,
        Method::GET,
        "/api/v1/users/me",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(profile["data"]["permissions"]["post"]["own"], "1");
    assert_eq!(profile["data"]["is_admin"], false);

    // 管理员开关：授予后目标用户可以访问用户列表。
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &admin_path,
        json!({"is_admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        &app,
        &author_session,
        Method::GET,
        "/api/v1/users",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = request(
        &app,
        &admin_session,
        Method::PUT,
        &admin_path,
        json!({"is_admin": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "demote failed: {body}");

    // 不能降级自己。
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &format!("/api/v1/users/{admin}/admin"),
        json!({"is_admin": false}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 组标签变更由管理员完成；普通用户被拒。
    let (status, _) = request(
        &app,
        &author_session,
        Method::PUT,
        &group_path,
        json!({"group": "member"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &group_path,
        json!({"group": "member"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let group: String = sqlx::query_scalar("SELECT group_key FROM users WHERE id = $1")
        .bind(target)
        .fetch_one(&db)
        .await
        .expect("persisted group");
    assert_eq!(group, "member");

    // 用户分页。
    let (status, first) = request(
        &app,
        &admin_session,
        Method::GET,
        "/api/v1/users?page_size=1",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["meta"]["has_more"], true);
    let cursor = first["meta"]["next_cursor"].as_str().expect("first cursor");
    let (status, second) = request(
        &app,
        &admin_session,
        Method::GET,
        &format!("/api/v1/users?page_size=1&cursor={cursor}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(first["data"][0]["id"], second["data"][0]["id"]);

    // 封禁：写入独立记录、登录被拒并携带解封时间与原因；解封后恢复。
    let ban_path = format!("/api/v1/users/{target}/ban");
    let (status, banned_user) = request(
        &app,
        &admin_session,
        Method::PUT,
        &ban_path,
        json!({"reason": "spam", "until": "2099-01-01T00:00:00Z"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(banned_user["data"]["status"], "banned");
    assert_eq!(banned_user["data"]["ban"]["reason"], "spam");
    let banned_login = auth.issue_session(target, None, None).await;
    assert!(
        matches!(
            banned_login,
            Err(blog_backend::service::auth::AuthError::AccountBanned { .. })
        ),
        "unexpected login result: {banned_login:?}"
    );
    let (status, problem) = request(
        &app,
        &author_session,
        Method::GET,
        "/api/v1/users/me",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|uri| uri.ends_with("/account-banned"))
    );
    assert_eq!(problem["ban_reason"], "spam");
    let (status, _) = request(&app, &admin_session, Method::DELETE, &ban_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        auth.issue_session(target, None, None).await.is_ok(),
        "解封后应能重新签发会话"
    );

    // 审计写入失败时权限变更整体回滚。
    sqlx::raw_sql(
        "CREATE FUNCTION refuse_audit() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN RAISE EXCEPTION 'test-only audit failure'; END;
         $$;
         CREATE TRIGGER refuse_audit BEFORE INSERT ON audit_logs
            FOR EACH ROW EXECUTE FUNCTION refuse_audit();",
    )
    .execute(&db)
    .await
    .expect("install audit failure");
    let (status, _) = request(
        &app,
        &admin_session,
        Method::PUT,
        &permissions_path,
        json!({
            "permissions": {
                "post": {"own": "F", "other": "F"},
                "comment": {"own": "F", "other": "F"},
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let stored: Value =
        sqlx::query_scalar("SELECT permissions FROM user_permissions WHERE user_id = $1")
            .bind(target)
            .fetch_one(&db)
            .await
            .expect("stored permissions");
    assert_eq!(stored["post"]["own"], "1");
}

async fn publishing_app(db: &PgPool) -> (Router, LoginSuccess, Uuid) {
    let root = seed_user(db, "publisher", "root").await;
    let (app, auth) = test_app(db, root).await;
    let session = auth.issue_session(root, None, None).await.unwrap();
    let id = sqlx::query_scalar(
        "INSERT INTO articles (slug,title,author_id,locale)
         VALUES ('live-test','A & <B>', $1, 'zh-CN') RETURNING id",
    )
    .bind(root)
    .fetch_one(db)
    .await
    .unwrap();
    (app, session, id)
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn manual_publish_makes_future_article_visible_now(db: PgPool) {
    let (app, user, id) = publishing_app(&db).await;
    let (status, _) = request(
        &app,
        &user,
        Method::PUT,
        &format!("/api/v1/articles/{id}/status"),
        json!({"status": "scheduled", "publish_at": jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1)}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        &app,
        &user,
        Method::PUT,
        &format!("/api/v1/articles/{id}/status"),
        json!({"status": "published"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = anonymous(&app, "/api/v1/articles/live-test").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data = &serde_json::from_str::<Value>(&body).unwrap()["data"];
    assert_eq!(data["status"], "published");
    assert!(data["publish_at"].is_null());
}

async fn anonymous(app: &Router, path: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn archive_draft_is_conflict_without_audit(db: PgPool) {
    let (app, user, id) = publishing_app(&db).await;
    let (status, _) = request(
        &app,
        &user,
        Method::PUT,
        &format!("/api/v1/articles/{id}/status"),
        json!({"status": "archived"}),
    )
    .await;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE action='article.archived' AND target_id=$1",
    )
    .bind(id.to_string())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((status, count), (StatusCode::CONFLICT, 0));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn pagination_settings_control_defaults_limits_and_cursors(db: PgPool) {
    let (app, user, _) = publishing_app(&db).await;
    sqlx::query(
        "INSERT INTO articles (slug,title,author_id,status,published_at)
         SELECT 'item-'||i,'item',author_id,'published',now()
         FROM articles CROSS JOIN generate_series(1,3) i",
    )
    .execute(&db)
    .await
    .unwrap();
    let (status, body) = request(
        &app,
        &user,
        Method::PATCH,
        "/api/v1/settings",
        json!({"content.default_page_size":1,"content.max_page_size":2}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (suffix, size) in [("", 1), ("?page_size=10", 2)] {
        let (status, body) = anonymous(&app, &format!("/api/v1/articles{suffix}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let page: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(page["meta"]["page_size"], size);
        assert_eq!(page["data"].as_array().unwrap().len(), size);
        assert!(page["meta"]["next_cursor"].is_string());
    }
    let (_, audit) = request(
        &app,
        &user,
        Method::GET,
        "/api/v1/audit-logs?page_size=10",
        Value::Null,
    )
    .await;
    assert_eq!(audit["meta"]["page_size"], 2);
    assert_eq!(
        anonymous(&app, "/api/v1/articles?page_size=0").await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn xml_tracks_publication_archive_and_deletion_without_build(db: PgPool) {
    let (app, user, id) = publishing_app(&db).await;
    let (status, index) = anonymous(&app, "/sitemap-index.xml").await;
    assert_eq!(status, StatusCode::OK);
    assert!(index.contains("/sitemap-0.xml"));
    assert_eq!(
        anonymous(&app, "/sitemap-1.xml").await.0,
        StatusCode::NOT_FOUND
    );
    for (action, visible) in [
        ("", false),
        ("published", true),
        ("archived", false),
        ("published", true),
        ("delete", false),
    ] {
        if !action.is_empty() {
            let (method, path, payload) = if action == "delete" {
                (
                    Method::DELETE,
                    "/api/v1/articles/live-test".to_owned(),
                    json!({}),
                )
            } else {
                (
                    Method::PUT,
                    format!("/api/v1/articles/{id}/status"),
                    json!({"status": action}),
                )
            };
            let (status, body) = request(&app, &user, method, &path, payload).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        for path in ["/rss.xml", "/sitemap-0.xml", "/en/rss.xml"] {
            let (status, body) = anonymous(&app, path).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(
                body.contains("/articles/live-test"),
                visible && path != "/en/rss.xml",
                "{action} {path}"
            );
            if visible && path == "/rss.xml" {
                assert!(body.contains("A &amp; &lt;B&gt;"));
            }
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn english_feed_uses_public_dates_and_sitemap_spans_parts(db: PgPool) {
    let (app, _, _) = publishing_app(&db).await;
    sqlx::query(
        "INSERT INTO articles (slug,title,author_id,status,publish_at,locale)
         SELECT 'timed-'||i, 'Post', author_id, 'scheduled', now()+i*interval '1 day','en'
         FROM articles CROSS JOIN generate_series(-21,1) i",
    )
    .execute(&db)
    .await
    .unwrap();
    let (_, rss) = anonymous(&app, "/en/rss.xml").await;
    assert_eq!(rss.matches("<item>").count(), 20);
    assert!(rss.contains("/en/articles/timed-0</link>"));
    assert!(!rss.contains("timed-1</link>"));
    assert!(!rss.contains("timed--20</link>"));
    assert!(!anonymous(&app, "/rss.xml").await.1.contains("timed-"));
    sqlx::query(
        "INSERT INTO pages (slug,title,author_id,status,published_at)
         SELECT 'page-'||i, 'Page', author_id, 'published', now()
         FROM articles CROSS JOIN generate_series(1,9971) i WHERE slug='live-test'",
    )
    .execute(&db)
    .await
    .unwrap();
    let (_, index) = anonymous(&app, "/sitemap-index.xml").await;
    assert!(index.contains("/sitemap-1.xml"));
    let (_, first) = anonymous(&app, "/sitemap-0.xml").await;
    assert!(first.contains("/en/articles/timed-0</loc>"));
    assert!(!first.contains("/en/articles/timed-1</loc>"));
    assert_eq!(first.matches("<url>").count(), 10_000);
    assert_eq!(
        anonymous(&app, "/sitemap-1.xml")
            .await
            .1
            .matches("<url>")
            .count(),
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn password_change_invalidates_old_sessions_and_renews_current_one(db: PgPool) {
    let root = seed_user(&db, "session-root", "root").await;
    let user = seed_user(&db, "session-user", "member").await;
    let (app, auth) = test_app(&db, root).await;
    let current_password = "first credential for tests";
    let hash = auth.hash_password(current_password).await.unwrap();
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(user)
        .bind(&hash)
        .execute(&db)
        .await
        .unwrap();
    let session = auth.issue_session(user, None, None).await.unwrap();

    let (status, cookies, body) = request_with_cookies(
        &app,
        &session,
        Method::PUT,
        "/api/v1/users/me/password",
        json!({
            "current_password": current_password,
            "new_password": "second credential for tests",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for name in [
        CookieKind::AccessToken.name(false),
        CookieKind::RefreshToken.name(false),
        CookieKind::CsrfToken.name(false),
    ] {
        assert!(
            cookies
                .iter()
                .any(|cookie| cookie.starts_with(&format!("{name}="))),
            "missing renewed {name} cookie: {cookies:?}"
        );
    }

    let version: i64 = sqlx::query_scalar("SELECT session_version FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(version, 1, "password change must bump the session version");

    let (status, body) =
        request(&app, &session, Method::GET, "/api/v1/users/me", Value::Null).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "old access token should be rejected: {body}"
    );
    assert!(
        auth.refresh(&user.to_string(), &session.refresh_token)
            .await
            .is_err(),
        "old refresh token should be rejected"
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn logout_all_invalidates_already_issued_access_tokens(db: PgPool) {
    let root = seed_user(&db, "logout-root", "root").await;
    let user = seed_user(&db, "logout-user", "member").await;
    let (app, auth) = test_app(&db, root).await;
    let session = auth.issue_session(user, None, None).await.unwrap();

    let (status, body) = request(
        &app,
        &session,
        Method::DELETE,
        "/api/v1/auth/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let version: i64 = sqlx::query_scalar("SELECT session_version FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(version, 1);
    let (status, body) =
        request(&app, &session, Method::GET, "/api/v1/users/me", Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn forced_two_factor_enrollment_follows_is_admin_not_group_label(db: PgPool) {
    let root = seed_user(&db, "policy-root", "root").await;
    let user = seed_user(&db, "policy-reader", "reader").await;
    let (_, auth) = test_app(&db, root).await;
    let hash = auth
        .hash_password("a sufficiently long credential")
        .await
        .unwrap();
    sqlx::query("UPDATE users SET is_admin = true, password_hash = $2 WHERE id = $1")
        .bind(user)
        .bind(&hash)
        .execute(&db)
        .await
        .unwrap();

    let outcome = auth
        .login(
            "policy-reader",
            "a sufficiently long credential",
            None,
            None,
            "admins",
        )
        .await
        .unwrap();
    assert!(
        matches!(outcome, LoginOutcome::Enrollment(_)),
        "is_admin=true must require enrollment even when the group is reader"
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn private_article_access_and_slug_history(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let reader = seed_user(&db, "reader", "member").await;
    let author = seed_user(&db, "writer", "author").await;
    let (app, auth) = test_app(&db, root).await;
    let reader = auth.issue_session(reader, None, None).await.unwrap();
    let author = auth.issue_session(author, None, None).await.unwrap();
    let admin = auth.issue_session(root, None, None).await.unwrap();
    let (status, created) = request(
        &app,
        &author,
        Method::POST,
        "/api/v1/articles",
        json!({"title":"Private","slug":"private-old","content_md":"hidden"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["data"]["id"].as_str().unwrap();
    let old = "/api/v1/articles/private-old";
    assert_eq!(
        request(
            &app,
            &author,
            Method::PATCH,
            old,
            json!({"slug":"private-new"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let guest = app
        .clone()
        .oneshot(Request::get(old).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(guest.status(), StatusCode::NOT_FOUND);
    assert!(!guest.headers().contains_key(header::LOCATION));
    for key in ["private-new", "private-old", id, "private-new/comments"] {
        assert_eq!(
            request(
                &app,
                &reader,
                Method::GET,
                &format!("/api/v1/articles/{key}"),
                Value::Null
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    for query in ["status=draft", "q=Private"] {
        let (status, list) = request(
            &app,
            &reader,
            Method::GET,
            &format!("/api/v1/articles?{query}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["data"], json!([]));
    }
    for session in [&author, &admin] {
        assert_eq!(
            request(&app, session, Method::GET, old, Value::Null)
                .await
                .0,
            StatusCode::MOVED_PERMANENTLY
        );
        assert_eq!(
            request(
                &app,
                session,
                Method::GET,
                "/api/v1/articles/private-new",
                Value::Null
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    // The two permission scopes are independent even for a custom editor.
    for user in [author.user.id, reader.user.id] {
        sqlx::query("UPDATE user_permissions SET permissions=jsonb_set(permissions,'{post}',$2) WHERE user_id=$1")
            .bind(user).bind(json!({"own":"0","other":"4"})).execute(&db).await.unwrap();
    }
    for (session, expected) in [(&author, 0), (&reader, 1)] {
        let (status, list) = request(
            &app,
            session,
            Method::GET,
            "/api/v1/articles?status=draft",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["data"].as_array().unwrap().len(), expected);
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn pending_articles_require_review(db: PgPool) {
    sqlx::query("UPDATE site_settings SET value='true' WHERE key='content.post_requires_approval'")
        .execute(&db)
        .await
        .unwrap();
    let root = seed_user(&db, "testroot", "root").await;
    let author = seed_user(&db, "writer", "author").await;
    let (app, auth) = test_app(&db, root).await;
    let author = auth.issue_session(author, None, None).await.unwrap();
    let admin = auth.issue_session(root, None, None).await.unwrap();
    let (status, created) = request(
        &app,
        &author,
        Method::POST,
        "/api/v1/articles",
        json!({"title":"Review","slug":"review-me","content_md":"hidden"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["data"]["status"], "pending");
    let path = format!(
        "/api/v1/articles/{}/status",
        created["data"]["id"].as_str().unwrap()
    );
    for state in ["pending", "draft"] {
        for action in ["published", "scheduled"] {
            let (status, _) = request(
                &app,
                &author,
                Method::PUT,
                &path,
                json!({"status":action,"publish_at":"2099-12-31T00:00:00Z"}),
            )
            .await;
            assert_eq!(status, StatusCode::CONFLICT, "{state} to {action}");
        }
        if state == "pending" {
            assert_eq!(
                request(
                    &app,
                    &admin,
                    Method::PUT,
                    &path,
                    json!({"status":"rejected"})
                )
                .await
                .0,
                StatusCode::OK
            );
        }
    }
    assert_eq!(
        request(
            &app,
            &admin,
            Method::PUT,
            &path,
            json!({"status":"approved"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let public = app
        .oneshot(
            Request::get("/api/v1/articles/review-me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(public.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn replay_revokes_access_and_refresh_and_writes_audit(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, auth) = test_app(&db, root).await;
    let first = auth.issue_session(root, None, None).await.unwrap();
    let second = auth.issue_session(root, None, None).await.unwrap();
    let refresh = || {
        app.clone().oneshot(
            Request::put("/api/v1/auth/sessions/current")
                .header(
                    header::COOKIE,
                    format!(
                        "{}={}",
                        CookieKind::RefreshToken.name(false),
                        first.refresh_token
                    ),
                )
                .body(Body::empty())
                .unwrap(),
        )
    };
    let rotated = refresh().await.unwrap();
    assert_eq!(rotated.status(), StatusCode::OK);
    let successor = rotated
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|cookie| {
            cookie
                .to_str()
                .ok()?
                .strip_prefix(&format!("{}=", CookieKind::RefreshToken.name(false)))?
                .split(';')
                .next()
        })
        .unwrap();
    assert_eq!(refresh().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        request(&app, &second, Method::GET, "/api/v1/users/me", Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    for token in [successor, &second.refresh_token] {
        assert!(auth.refresh(&root.to_string(), token).await.is_err());
    }
    // Repeating the old replay cannot revoke a later, independent sign-in.
    let newer = auth.issue_session(root, None, None).await.unwrap();
    assert_eq!(refresh().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert!(
        auth.refresh(&root.to_string(), &newer.refresh_token)
            .await
            .is_ok()
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE actor_id=$1 AND action='auth.refresh_reuse'",
    )
    .bind(root)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn totp_setup_requires_post_and_csrf(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, auth) = test_app(&db, root).await;
    let session = auth.issue_session(root, None, None).await.unwrap();
    let path = "/api/v1/auth/2fa/totp";
    assert_eq!(
        request(&app, &session, Method::GET, path, Value::Null)
            .await
            .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    let missing = Request::post(path)
        .header(
            header::COOKIE,
            format!(
                "{}={}",
                CookieKind::AccessToken.name(false),
                session.access_token
            ),
        )
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(missing).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, &session, Method::POST, path, Value::Null)
            .await
            .0,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn production_writes_require_same_origin_metadata(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, _) = configured_app(&db, root, false).await;
    for (origin, site, allowed) in [
        (None, None, false),
        (Some("https://blog.test"), None, false),
        (None, Some("same-origin"), false),
        (Some("https://evil.test"), Some("same-origin"), false),
        (Some("https://blog.test"), Some("cross-site"), false),
        (Some("https://blog.test"), Some("same-origin"), true),
    ] {
        let mut req = Request::put("/api/v1/auth/sessions/current");
        if let Some(origin) = origin {
            req = req.header(header::ORIGIN, origin);
        }
        if let Some(site) = site {
            req = req.header("sec-fetch-site", site);
        }
        let response = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            if allowed {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::FORBIDDEN
            },
            "{origin:?}, {site:?}"
        );
    }
}

/// 启用 `Secure` 后 Cookie 名带前缀：带前缀的能认证，改名之前的旧名字一律不认。
#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn secure_cookies_use_prefixed_names_and_legacy_names_are_ignored(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, auth) = configured_app(&db, root, false).await;
    let session = auth.issue_session(root, None, None).await.unwrap();
    let other = auth.issue_session(root, None, None).await.unwrap();

    let me = |cookie: String| {
        app.clone().oneshot(
            Request::get("/api/v1/users/me")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
    };
    assert_eq!(
        me(format!(
            "{}={}",
            CookieKind::AccessToken.name(true),
            session.access_token
        ))
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        me(format!("access_token={}", session.access_token))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED,
        "旧名字的 Cookie 不应再被当成凭据"
    );

    let refresh = |cookie: String| {
        app.clone().oneshot(
            Request::put("/api/v1/auth/sessions/current")
                .header(header::ORIGIN, "https://blog.test")
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
    };
    let rotated = refresh(format!(
        "{}={}",
        CookieKind::RefreshToken.name(true),
        session.refresh_token
    ))
    .await
    .unwrap();
    assert_eq!(rotated.status(), StatusCode::OK);
    let cookies: Vec<String> = rotated
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect();
    for name in [
        "__Host-access_token=",
        "__Secure-refresh_token=",
        "__Host-csrf_token=",
    ] {
        assert!(
            cookies.iter().any(|cookie| cookie.starts_with(name)),
            "missing {name}: {cookies:?}"
        );
    }
    // 旧名字的刷新令牌不被接受，而且不会被当成「重放」而吊销那个会话。
    assert_eq!(
        refresh(format!("refresh_token={}", other.refresh_token))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        me(format!(
            "{}={}",
            CookieKind::AccessToken.name(true),
            other.access_token
        ))
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn malformed_query_returns_generic_problem(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let (app, auth) = test_app(&db, root).await;
    let session = auth.issue_session(root, None, None).await.unwrap();
    for path in ["articles", "pages", "users"] {
        let (status, problem) = request(
            &app,
            &session,
            Method::GET,
            &format!("/api/v1/{path}?page_size=bad"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(problem["status"], 400);
        assert!(!problem.to_string().contains("invalid digit"));
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn reactions_on_missing_article_are_not_found_and_status_hint_names_ban(db: PgPool) {
    let root = seed_user(&db, "testroot", "root").await;
    let target = seed_user(&db, "testauthor", "author").await;
    let (app, auth) = test_app(&db, root).await;
    let session = auth.issue_session(root, None, None).await.unwrap();
    let missing = Uuid::new_v4();

    // 不存在的文章：四个端点都不能因为外键冲突而返回 500。
    for (method, suffix) in [
        (Method::PUT, "like"),
        (Method::DELETE, "like"),
        (Method::PUT, "bookmark"),
        (Method::DELETE, "bookmark"),
    ] {
        let (status, body) = request(
            &app,
            &session,
            method.clone(),
            &format!("/api/v1/articles/{missing}/{suffix}"),
            Value::Null,
        )
        .await;
        assert_ne!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{method} {suffix}: {body}"
        );
        if method == Method::PUT {
            assert_eq!(status, StatusCode::NOT_FOUND, "{suffix}: {body}");
            assert_eq!(
                body["type"],
                "https://blog-backend.local/problems/not-found"
            );
        } else {
            // 删除不存在的互动仍然是幂等的 200。
            assert_eq!(status, StatusCode::OK, "{suffix}: {body}");
        }
    }
    for (table, count) in [
        (
            "likes",
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM likes")
                .fetch_one(&db)
                .await
                .unwrap(),
        ),
        (
            "bookmarks",
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM bookmarks")
                .fetch_one(&db)
                .await
                .unwrap(),
        ),
    ] {
        assert_eq!(count, 0, "{table} must stay empty");
    }

    // 存在的文章照常成功，并且可以再次 PUT。
    let article: Uuid = sqlx::query_scalar(
        "INSERT INTO articles (slug,title,author_id,locale)
         VALUES ('reaction-test','Reaction test',$1,'zh-CN') RETURNING id",
    )
    .bind(root)
    .fetch_one(&db)
    .await
    .unwrap();
    for _ in 0..2 {
        let (status, body) = request(
            &app,
            &session,
            Method::PUT,
            &format!("/api/v1/articles/{article}/like"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["like_count"], 1);
    }
    let (status, body) = request(
        &app,
        &session,
        Method::PUT,
        &format!("/api/v1/articles/{article}/bookmark"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["bookmarked"], true);

    // 软删除的文章同样视为不存在。
    sqlx::query("UPDATE articles SET deleted_at = now() WHERE id = $1")
        .bind(article)
        .execute(&db)
        .await
        .unwrap();
    let (status, body) = request(
        &app,
        &session,
        Method::PUT,
        &format!("/api/v1/articles/{article}/like"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // PATCH /users/{id} 拒绝 status 时，提示必须指向真实存在的端点。
    let (status, body) = request(
        &app,
        &session,
        Method::PATCH,
        &format!("/api/v1/users/{target}"),
        json!({"status": "banned"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let message = body["errors"][0]["message"].as_str().unwrap_or_default();
    assert_eq!(message, "use PUT /api/v1/users/{id}/ban instead");
}

#[path = "permission_writes/publication.rs"]
mod publication;

#[path = "permission_writes/limits.rs"]
mod limits;

#[cfg(feature = "real-e2e")]
#[path = "permission_writes/browser.rs"]
mod browser;

#[path = "permission_writes/monitoring.rs"]
mod monitoring;
