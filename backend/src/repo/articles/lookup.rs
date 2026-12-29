use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::{ArticleRow, row_to_article};
use crate::repo::{RepoError, map_sqlx};

/// 取单篇文章（按 slug）。
///
/// # Errors
/// 数据库错误。
pub async fn find_by_slug<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    slug: &str,
) -> Result<Option<ArticleRow>, RepoError> {
    lookup(executor, None, slug).await
}

/// Resolve an article id first, falling back to a literal legacy slug.
///
/// # Errors
/// Database errors.
pub async fn find_by_key<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    key: &str,
) -> Result<Option<ArticleRow>, RepoError> {
    lookup(executor, Uuid::parse_str(key).ok(), key).await
}

async fn lookup<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    candidate: Option<Uuid>,
    slug: &str,
) -> Result<Option<ArticleRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT id, slug::text AS slug, title, summary, content_md, reading_minutes, locale, category_id, author_id,
               status::text AS status, published_at, publish_at, view_count, allow_comment,
               require_comment_approval, created_at, updated_at, read_at
        FROM article_reads
        WHERE id = article_id_for_key($1, $2) AND deleted_at IS NULL
        ",
    )
    .bind(candidate)
    .bind(slug)
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(row_to_article))
}

/// Lock before merging a partial edit with the current article.
///
/// # Errors
/// Database errors.
pub async fn lock_by_slug(
    conn: &mut PgConnection,
    slug: &str,
) -> Result<Option<ArticleRow>, RepoError> {
    let id = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM articles WHERE slug = $1 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(slug)
    .fetch_optional(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    match id {
        Some(id) => find_by_id(conn, id).await,
        None => Ok(None),
    }
}

/// 取单篇文章（按 id）。
///
/// # Errors
/// 数据库错误。
pub async fn find_by_id<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    id: Uuid,
) -> Result<Option<ArticleRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT id, slug::text AS slug, title, summary, content_md, reading_minutes, locale, category_id, author_id,
               status::text AS status, published_at, publish_at, view_count, allow_comment,
               require_comment_approval, created_at, updated_at, read_at
        FROM article_reads
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(row_to_article))
}

/// Resolve the canonical view counter without loading the Markdown.
///
/// # Errors
/// Database errors.
pub async fn public_counter(pool: &PgPool, key: &str) -> Result<Option<(Uuid, i64)>, RepoError> {
    sqlx::query_as(
        "SELECT id, view_count FROM article_reads
         WHERE deleted_at IS NULL
           AND id = article_id_for_key($1, $2)
           AND is_public",
    )
    .bind(Uuid::parse_str(key).ok())
    .bind(key)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)
}

/// Atomically count a browser visit to a publicly visible article.
///
/// # Errors
/// Database errors.
pub async fn record_view(pool: &PgPool, key: &str) -> Result<Option<i64>, RepoError> {
    sqlx::query_scalar(
        "UPDATE articles SET view_count = view_count + 1
         WHERE deleted_at IS NULL
           AND id = article_id_for_key($1, $2)
           AND ((status = 'published' AND published_at <= now())
             OR (status = 'scheduled' AND publish_at <= now()))
         RETURNING view_count",
    )
    .bind(Uuid::parse_str(key).ok())
    .bind(key)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)
}
