use anyhow::Context;
use blog_backend::repo::{
    articles::{self, ArticleSort, Cursor, ListFilter},
    catalog,
};
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL"]
async fn publication_time_round_trips_with_microsecond_precision(
    pool: PgPool,
) -> anyhow::Result<()> {
    let time: jiff_sqlx::Timestamp = serde_json::from_str(r#""2026-01-01T00:00:00.123456+08:00""#)?;
    let stored: jiff_sqlx::Timestamp = sqlx::query_scalar("SELECT $1::timestamptz")
        .bind(time)
        .fetch_one(&pool)
        .await?;
    assert_eq!(serde_json::to_value(stored)?, "2025-12-31T16:00:00.123456Z");
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL"]
async fn article_lists_search_literal_text_without_fetching_the_body(
    pool: PgPool,
) -> anyhow::Result<()> {
    let author = seed_author(&pool).await?;
    let exact_id: Uuid = sqlx::query_scalar(
        "INSERT INTO articles (slug, title, content_md, author_id, status, published_at, locale)
         VALUES ('exact', 'Exact', $1, $2, 'published', now(), 'en') RETURNING id",
    )
    .bind(format!(
        r"50%_off\sale {} ```{}```",
        "word ".repeat(399),
        "code ".repeat(800)
    ))
    .bind(author)
    .fetch_one(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO articles (slug, title, author_id, status, published_at)
         VALUES ('wildcard', '50 percent Zoffsale', $1, 'published', now())",
    )
    .bind(author)
    .execute(&pool)
    .await?;

    let filter = ListFilter {
        query: Some(r"50%_off\sale".to_owned()),
        ..ListFilter::default()
    };
    let page = articles::list(&pool, &filter, ArticleSort::UpdatedAtDesc, None, 2).await?;
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, exact_id);
    assert!(page.items[0].content_md.is_none());
    assert_eq!(page.items[0].reading_minutes, 2);
    assert_eq!(page.items[0].locale, "en");
    let detail = articles::find_by_id(&pool, exact_id)
        .await?
        .context("article detail exists")?;
    assert!(
        detail
            .content_md
            .as_deref()
            .context("detail body is present")?
            .contains("50%_off")
    );

    assert_eq!(articles::record_view(&pool, "exact").await?, Some(1));
    assert_eq!(
        articles::record_view(&pool, &exact_id.to_string()).await?,
        Some(2)
    );
    let counted = articles::find_by_id(&pool, exact_id)
        .await?
        .context("article detail exists")?;
    assert_eq!(counted.updated_at, detail.updated_at);
    let ranked = articles::list(
        &pool,
        &ListFilter::default(),
        ArticleSort::ViewCountDesc,
        None,
        1,
    )
    .await?;
    assert_eq!(ranked.items[0].id, exact_id);
    assert_eq!(ranked.items[0].view_count, 2);
    let after = Cursor::decode(
        ranked
            .next_cursor
            .as_deref()
            .context("next cursor is present")?,
    )
    .context("next cursor is valid")?;
    let next = articles::list(
        &pool,
        &ListFilter::default(),
        ArticleSort::ViewCountDesc,
        Some(after),
        1,
    )
    .await?;
    assert_eq!(next.items[0].slug, "wildcard");
    assert_eq!(next.items[0].locale, "zh-CN");
    assert!(next.next_cursor.is_none());
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL"]
async fn content_cursor_keeps_items_with_equal_sort_values(pool: PgPool) -> anyhow::Result<()> {
    let author = seed_author(&pool).await?;
    sqlx::query(
        "INSERT INTO categories (slug, name, owner_id) VALUES ('first', '中:文', $1), ('second', '中:文', $1)",
    )
    .bind(author)
    .execute(&pool)
    .await?;
    let first = catalog::list_categories(&pool, None, 1)
        .await?
        .pop()
        .context("page item exists")?;
    let second = catalog::list_categories(&pool, Some((&first.name, first.id)), 1)
        .await?
        .pop()
        .context("page item exists")?;
    assert_ne!(first.id, second.id);

    sqlx::query(
        "INSERT INTO pages (slug, title, author_id, status, created_at, published_at)
         VALUES ('first', 'A published page', $1, 'published', now(), now()),
                ('second', 'A draft page', $1, 'draft', now(), NULL)",
    )
    .bind(author)
    .execute(&pool)
    .await?;
    let first = catalog::list_pages(&pool, true, None, None, 1)
        .await?
        .pop()
        .context("page item exists")?;
    let after = (
        true,
        first.published_at.context("first page is published")?,
        first.id,
    );
    let second = catalog::list_pages(&pool, true, None, Some(after), 1)
        .await?
        .pop()
        .context("page item exists")?;
    assert_eq!(first.slug, "first");
    assert_eq!(second.slug, "second");
    Ok(())
}

async fn seed_author(pool: &PgPool) -> sqlx::Result<Uuid> {
    sqlx::query_scalar(
        "INSERT INTO users (username, email, password_hash, display_name, group_key)
         VALUES ('author', 'author@example.test', 'a-test-password-hash', 'Author', 'author') RETURNING id",
    )
    .fetch_one(pool)
    .await
}
