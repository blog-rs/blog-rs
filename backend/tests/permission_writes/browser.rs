//! Opt-in: a temporary database, the actual Axum router and the Pingora binary.
//! The browser uses public HTTP endpoints. No access tokens or bypass routes.
use super::*;
use std::{
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

async fn seed_site(db: &PgPool, owner: Uuid, writer: Uuid, posts: i32) {
    let category: Uuid = sqlx::query_scalar(
        "INSERT INTO categories (slug,name,owner_id) VALUES ('notes','Test notes',$1) RETURNING id",
    )
    .bind(owner)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO articles (slug,title,content_md,author_id,category_id,status,published_at)
       SELECT 'issue-'||i, 'Match '||i, 'Body '||i||' [source](https://outside.test/read)', $1, $2,'published',now()- i * interval '5 minutes'
       FROM generate_series(1,$3::int) AS i")
        .bind(writer).bind(category).bind(posts).execute(db).await.unwrap();
    sqlx::query(
        "INSERT INTO pages (slug,title,content_md,author_id,status,published_at)
            VALUES ('info','Info','[source](https://outside.test/read)',$1,'published',now())",
    )
    .bind(owner)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO slug_history(resource_type,resource_id,old_slug)
                 SELECT 'page',id,'prior-info' FROM pages WHERE slug='info'",
    )
    .execute(db)
    .await
    .unwrap();
}

async fn run_driver(
    stage: &'static str,
    upstream: std::net::SocketAddr,
    token: &str,
    password: &str,
) {
    let mut driver = Command::new("node");
    driver
        .current_dir("../frontend")
        .arg("scripts/real-browser.mjs")
        .arg(stage)
        .env("BLOG_TEST_UPSTREAM", upstream.to_string())
        .env("BLOG_TEST_PASSWORD", password)
        .env("BLOG_CI_TOKEN", token)
        .env_remove("DATABASE_URL")
        .env_remove("BLOG_TEST_DATABASE_URL")
        .env_remove("BLOG_TEST_VALKEY_URL")
        .env_remove("BLOG_JWT_SECRET");
    let completed = tokio::task::spawn_blocking(move || driver.status())
        .await
        .unwrap()
        .unwrap();
    assert!(completed.success(), "browser driver failed during {stage}");
}

// The scheduled test-only rebuild exercises real HTTP, DB and cache access.
// It never receives production credentials or invokes browser admin actions.
#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires disposable PostgreSQL, Valkey, pnpm and the debug gateway"]
async fn rebuild_site(db: PgPool) {
    let owner = seed_user(&db, "reviewroot", "root").await;
    let writer = seed_user(&db, "reviewwriter", "author").await;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let (app, _) = app_with_ci(&db, owner, true, Some((&token, 1200))).await;
    seed_site(&db, owner, writer, 125).await;
    run_stage("rebuild", app, &token, "", 125).await;
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires dedicated PostgreSQL, Valkey, pnpm, Chromium and the debug gateway"]
async fn real_site(db: PgPool) {
    let owner = seed_user(&db, "reviewroot", "root").await;
    let writer = seed_user(&db, "reviewwriter", "author").await;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let password = Uuid::new_v4().to_string();
    let (app, auth) = app_with_ci(&db, owner, true, Some((&token, 1200))).await;
    let hash = auth.hash_password(&password).await.unwrap();
    sqlx::query("UPDATE users SET password_hash=$1 WHERE id=$2")
        .bind(hash)
        .bind(owner)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE site_settings SET value=to_jsonb('https://review.test'::text) WHERE key='site.base_url'").execute(&db).await.unwrap();
    run_stage("empty", app.clone(), &token, &password, 0).await;
    run_stage("limits", app.clone(), &token, &password, 0).await;
    seed_site(&db, owner, writer, 125).await;
    sqlx::query("UPDATE articles SET status='draft',published_at=NULL WHERE slug LIKE 'issue-%' AND substring(slug from 7)::int>105")
        .execute(&db).await.unwrap();
    let (public, _) = app_with_ci(&db, owner, true, None).await;
    run_stage("anonymous", public, &token, &password, 105).await;
    sqlx::query("UPDATE articles SET status='published',published_at=now() WHERE status='draft'")
        .execute(&db)
        .await
        .unwrap();
    run_stage("populated", app, &token, &password, 125).await;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='article.rejected'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(count, 0);
}

async fn run_stage(stage: &'static str, app: Router, token: &str, password: &str, expected: usize) {
    #[derive(Default)]
    struct Reads {
        all: AtomicUsize,
        comments: AtomicUsize,
        articles: AtomicUsize,
    }
    let reads = Arc::new(Reads::default());
    let counter = reads.clone();
    let app = app.layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let counter = counter.clone();
            async move {
                let path = request.uri().path();
                if stage == "anonymous" || request.headers().contains_key("x-blog-ci-token") {
                    counter.all.fetch_add(1, Ordering::Relaxed);
                    if path.ends_with("/comments") {
                        counter.comments.fetch_add(1, Ordering::Relaxed);
                    }
                    if path.starts_with("/api/v1/articles/issue-") {
                        counter.articles.fetch_add(1, Ordering::Relaxed);
                    }
                }
                next.run(request).await
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    run_driver(stage, upstream, token, password).await;
    server.abort();
    assert_eq!(reads.comments.load(Ordering::Relaxed), 0);
    assert_eq!(reads.articles.load(Ordering::Relaxed), expected);
    eprintln!(
        "{stage}: {} upstream reads including {expected} article details and no comments",
        reads.all.load(Ordering::Relaxed)
    );
}
