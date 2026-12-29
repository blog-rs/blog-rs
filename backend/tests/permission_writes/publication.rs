use super::*;

async fn public_json(app: &Router, url: &str) -> Value {
    let (code, body) = anonymous(app, url).await;
    assert_eq!(code, StatusCode::OK, "{url}: {body}");
    serde_json::from_str(&body).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn reviewing_a_published_article_neither_lies_nor_records_an_event(db: PgPool) {
    let moderator = seed_user(&db, "moderator", "admin").await;
    let author = seed_user(&db, "writer", "author").await;
    let (app, auth) = test_app(&db, moderator).await;
    let session = auth.issue_session(moderator, None, None).await.unwrap();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO articles (slug,title,author_id,status,published_at)
        VALUES ('published','Published',$1,'published',now()) RETURNING id",
    )
    .bind(author)
    .fetch_one(&db)
    .await
    .unwrap();
    let path = format!("/api/v1/articles/{id}/status");
    for action in ["rejected", "approved"] {
        let (status, body) =
            request(&app, &session, Method::PUT, &path, json!({"status":action})).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE action IN ('article.approved','article.rejected')",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(count, 0);
    assert_eq!(
        public_json(&app, "/api/v1/articles/published").await["data"]["status"],
        "published"
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn simultaneous_approvals_commit_exactly_one_transition(db: PgPool) {
    let first = seed_user(&db, "firstadmin", "admin").await;
    let second = seed_user(&db, "secondadmin", "admin").await;
    let author = seed_user(&db, "writer", "author").await;
    let (app, auth) = test_app(&db, first).await;
    let a = auth.issue_session(first, None, None).await.unwrap();
    let b = auth.issue_session(second, None, None).await.unwrap();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO articles (slug,title,author_id,status)
        VALUES ('pending','Pending',$1,'pending') RETURNING id",
    )
    .bind(author)
    .fetch_one(&db)
    .await
    .unwrap();
    let path = format!("/api/v1/articles/{id}/status");
    let (one, two) = tokio::join!(
        request(&app, &a, Method::PUT, &path, json!({"status":"approved"})),
        request(&app, &b, Method::PUT, &path, json!({"status":"approved"}))
    );
    let (ok, rejected) = if one.0 == StatusCode::OK {
        (one, two)
    } else {
        (two, one)
    };
    assert_eq!(ok.0, StatusCode::OK);
    assert_eq!(ok.1["data"]["status"], "published");
    assert_eq!(rejected.0, StatusCode::CONFLICT);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='article.approved'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn due_posts_match_publication_time_on_every_read_before_scheduler(db: PgPool) {
    let root = seed_user(&db, "publisher", "root").await;
    let (app, auth) = test_app(&db, root).await;
    let cid: Uuid = sqlx::query_scalar(
        "INSERT INTO categories(slug,name,owner_id) VALUES('all','All',$1) RETURNING id",
    )
    .bind(root)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO articles(slug,title,author_id,category_id,status,created_at,published_at,publish_at) VALUES
        ('first','Match one',$1,$2,'published',now()-interval '1 day',now()-interval '1 hour',NULL),
        ('second','Match two',$1,$2,'scheduled',now()-interval '1 day',NULL,now()-interval '2 hours'),
        ('third','Match three',$1,$2,'published',now()-interval '1 day',now()-interval '3 hours',NULL),
        ('later','Match four',$1,$2,'scheduled',now(),NULL,now()+interval '1 day'),
        ('premature','Match five',$1,$2,'published',now(),now()+interval '1 day',NULL)")
        .bind(root).bind(cid).execute(&db).await.unwrap();
    let url = "/api/v1/articles?status=published&q=Match&page_size=1";
    let mut path = url.to_string();
    for slug in ["first", "second", "third"] {
        let page = public_json(&app, &path).await;
        assert_eq!(page["data"][0]["slug"], slug);
        if slug == "third" {
            assert!(page["meta"]["next_cursor"].is_null());
            break;
        }
        let cursor = page["meta"]["next_cursor"].as_str().unwrap();
        path = format!("{url}&cursor={cursor}");
    }
    for sort in ["updated_at", "created_at", "published_at", "view_count"] {
        let page = public_json(&app, &format!("/api/v1/articles?sort={sort}:desc")).await;
        assert_eq!(page["data"].as_array().unwrap().len(), 3);
    }
    let detail = public_json(&app, "/api/v1/articles/second").await;
    assert_eq!(detail["data"]["status"], "published");
    assert!(detail["data"]["published_at"].is_string());
    assert!(detail["data"]["publish_at"].is_null());
    assert_eq!(
        public_json(&app, "/api/v1/categories/all").await["data"]["article_count"],
        3
    );
    assert_eq!(
        anonymous(&app, "/api/v1/articles/second/comments").await.0,
        StatusCode::OK
    );
    assert!(
        anonymous(&app, "/rss.xml")
            .await
            .1
            .contains("/articles/second")
    );
    assert_eq!(
        anonymous(&app, "/api/v1/articles/later").await.0,
        StatusCode::NOT_FOUND
    );
    let session = auth.issue_session(root, None, None).await.unwrap();
    let id = detail["data"]["id"].as_str().unwrap();
    let (code, body) = request(
        &app,
        &session,
        Method::PUT,
        &format!("/api/v1/articles/{id}/status"),
        json!({"status":"archived"}),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(
        anonymous(&app, "/api/v1/articles/second").await.0,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn uuid_compatible_slugs_cannot_be_created_or_assigned(db: PgPool) {
    let (app, user, _) = publishing_app(&db).await;
    let key = "123456781234123412341234567890ab";
    let (code, body) = request(
        &app,
        &user,
        Method::POST,
        "/api/v1/articles",
        json!({"title":"Hex","slug":key,"content_md":"body"}),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (code, body) = request(
        &app,
        &user,
        Method::PATCH,
        "/api/v1/articles/live-test",
        json!({"slug":"12345678-1234-1234-1234-1234567890ab"}),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (code, body) = request(
        &app,
        &user,
        Method::POST,
        "/api/v1/articles",
        json!({"title":key,"content_md":"body"}),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{body}");
    assert_eq!(body["data"]["slug"], format!("post-{key}"));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn legacy_uuid_shaped_slugs_resolve_without_shadowing_real_ids(db: PgPool) {
    let root = seed_user(&db, "publisher", "root").await;
    let (app, _) = test_app(&db, root).await;
    let key = "123456781234123412341234567890ab";
    let id:Uuid=sqlx::query_scalar("INSERT INTO articles (slug,title,author_id,status,published_at) VALUES ($1,'legacy',$2,'published',now()) RETURNING id")
        .bind(key).bind(root).fetch_one(&db).await.unwrap();
    let path = format!("/api/v1/articles/{key}");
    assert_eq!(public_json(&app, &path).await["data"]["id"], id.to_string());
    assert_eq!(
        anonymous(&app, &format!("{path}/comments")).await.0,
        StatusCode::OK
    );
    let view = app
        .clone()
        .oneshot(
            Request::post(format!("{path}/views"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(view.status(), StatusCode::OK);
    assert_eq!(public_json(&app, &path).await["data"]["view_count"], 1);
    sqlx::query("INSERT INTO articles (id,slug,title,author_id,status,published_at) VALUES ($1,'canonical','current',$2,'published',now())")
        .bind(Uuid::parse_str(key).unwrap()).bind(root).execute(&db).await.unwrap();
    assert_eq!(public_json(&app, &path).await["data"]["slug"], "canonical");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn page_redirects_only_point_to_public_targets_and_uuid_category_slugs_resolve(db: PgPool) {
    let owner = seed_user(&db, "siteowner", "root").await;
    let (app, _) = test_app(&db, owner).await;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO pages (slug,title,author_id) VALUES ('draft-info','Draft',$1) RETURNING id",
    )
    .bind(owner)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO slug_history (resource_type,resource_id,old_slug) VALUES ('page',$1,'old-info')").bind(id).execute(&db).await.unwrap();
    assert_eq!(
        anonymous(&app, "/api/v1/pages/old-info").await.0,
        StatusCode::NOT_FOUND
    );
    let slug = "0123456789abcdeffedcba9876543210";
    sqlx::query("INSERT INTO categories (slug,name,owner_id) VALUES ($1,'Category',$2)")
        .bind(slug)
        .bind(owner)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        public_json(&app, &format!("/api/v1/categories/{slug}")).await["data"]["slug"],
        slug
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn deployment_origin_is_used_for_settings_and_feeds_and_cannot_drift(db: PgPool) {
    let owner = seed_user(&db, "siteowner", "root").await;
    let (app, auth) = test_app(&db, owner).await;
    let settings = public_json(&app, "/api/v1/settings").await;
    assert_eq!(settings["data"]["site.base_url"], "https://blog.test");
    for feed in [
        "/rss.xml",
        "/en/rss.xml",
        "/sitemap-index.xml",
        "/sitemap-0.xml",
    ] {
        assert!(
            anonymous(&app, feed).await.1.contains("https://blog.test/"),
            "{feed}"
        );
    }
    let session = auth.issue_session(owner, None, None).await.unwrap();
    let (status, body) = request(
        &app,
        &session,
        Method::PATCH,
        "/api/v1/settings",
        json!({"site.base_url":"https://wrong.test"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL and Valkey"]
async fn a_stale_approval_does_not_publish_a_just_rejected_submission(db: PgPool) {
    let first = seed_user(&db, "firstadmin", "admin").await;
    let second = seed_user(&db, "secondadmin", "admin").await;
    let author = seed_user(&db, "writer", "author").await;
    let (app, auth) = test_app(&db, first).await;
    let a = auth.issue_session(first, None, None).await.unwrap();
    let b = auth.issue_session(second, None, None).await.unwrap();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO articles (slug,title,author_id,status)
         VALUES ('pending','Pending',$1,'pending') RETURNING id",
    )
    .bind(author)
    .fetch_one(&db)
    .await
    .unwrap();
    let path = format!("/api/v1/articles/{id}/status");
    let rejected = request(
        &app,
        &a,
        Method::PUT,
        &path,
        json!({"status":"rejected","expected_status":"pending"}),
    )
    .await;
    assert_eq!(rejected.0, StatusCode::OK);
    assert_eq!(rejected.1["data"]["status"], "draft");
    for action in ["approved", "rejected"] {
        let response = request(
            &app,
            &b,
            Method::PUT,
            &path,
            json!({"status":action,"expected_status":"pending"}),
        )
        .await;
        assert_eq!(response.0, StatusCode::CONFLICT);
    }
    assert_eq!(
        anonymous(&app, "/api/v1/articles/pending").await.0,
        StatusCode::NOT_FOUND
    );
    let events: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_logs WHERE action LIKE 'article.%'")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(events, ["article.rejected"]);
}
