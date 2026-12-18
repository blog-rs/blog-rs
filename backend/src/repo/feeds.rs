//! Anonymous feed queries. Never include draft content, even for signed-in readers.

use super::{RepoError, map_sqlx};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

#[derive(sqlx::FromRow)]
pub(crate) struct Item {
    pub slug: String,
    pub title: String,
    pub summary: Option<String>,
    pub published: DateTime<Utc>,
    pub category: Option<String>,
}

pub(crate) async fn latest(db: &PgPool, locale: &str) -> Result<Vec<Item>, RepoError> {
    sqlx::query_as(
        r"
        SELECT a.slug::text AS slug, a.title, a.summary, c.name AS category,
               COALESCE(a.published_at,a.publish_at) AS published
        FROM articles a LEFT JOIN categories c ON c.id=a.category_id AND c.deleted_at IS NULL
        WHERE a.deleted_at IS NULL AND a.locale=$1
          AND ((a.status='published' AND a.published_at <= now())
            OR (a.status='scheduled' AND a.publish_at <= now()))
        ORDER BY published DESC,a.id DESC LIMIT 20",
    )
    .bind(locale)
    .fetch_all(db)
    .await
    .map_err(map_sqlx)
}

#[derive(sqlx::FromRow)]
pub(crate) struct Entry {
    pub path: String,
    pub alternate: Option<String>,
    pub updated: Option<DateTime<Utc>>,
    pub total: i64,
}

pub(crate) const PART_SIZE: i64 = 10_000;

/// The index requests just the first row and the total from the same set as the parts.
pub(crate) async fn sitemap(db: &PgPool, part: Option<u32>) -> Result<Vec<Entry>, RepoError> {
    sqlx::query_as(
        r"
        WITH localized(path) AS (
            VALUES ('/'),('/articles'),('/archive'),('/categories')
            UNION ALL SELECT '/categories/' || slug::text FROM categories WHERE deleted_at IS NULL
        ), entries(path,alternate,updated) AS (
            SELECT prefix || CASE WHEN path='/' AND prefix='/en' THEN '' ELSE path END,
                   path, NULL::timestamptz
            FROM localized CROSS JOIN (VALUES (''),('/en')) AS langs(prefix)
            UNION ALL
            SELECT CASE WHEN locale='en' THEN '/en' ELSE '' END || '/articles/' || slug::text,
                   NULL, updated_at
            FROM articles WHERE deleted_at IS NULL
              AND ((status='published' AND published_at <= now())
                OR (status='scheduled' AND publish_at <= now()))
            UNION ALL
            SELECT '/pages/' || slug::text, NULL, updated_at
            FROM pages WHERE deleted_at IS NULL AND status='published'
        )
        SELECT path, alternate, updated, count(*) OVER () AS total
        FROM entries ORDER BY path LIMIT $1 OFFSET $2",
    )
    .bind(if part.is_some() { PART_SIZE } else { 1_i64 })
    .bind(i64::from(part.unwrap_or_default()) * PART_SIZE)
    .fetch_all(db)
    .await
    .map_err(map_sqlx)
}
