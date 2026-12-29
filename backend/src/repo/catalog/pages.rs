use jiff_sqlx::Timestamp;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 页面行。
#[derive(Debug, Clone)]
pub struct PageRow {
    /// 主键。
    pub id: Uuid,
    /// slug。
    pub slug: String,
    /// 标题。
    pub title: String,
    /// Markdown。
    pub content_md: String,
    /// `draft` 或 `published`。
    pub status: String,
    /// 发布时间。
    pub published_at: Option<Timestamp>,
    /// 作者。
    pub author_id: Uuid,
    /// 创建时间。
    pub created_at: Timestamp,
    /// 更新时间。
    pub updated_at: Timestamp,
}

fn page_row(row: &sqlx::postgres::PgRow) -> PageRow {
    PageRow {
        id: row.get("id"),
        slug: row.get("slug"),
        title: row.get("title"),
        content_md: row.get("content_md"),
        status: row.get("status"),
        published_at: row.get("published_at"),
        author_id: row.get("author_id"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

/// 按 slug 取未删除页面。
///
/// # Errors
/// 数据库错误。
pub async fn find_page(pool: &PgPool, slug: &str) -> Result<Option<PageRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT id, slug::text AS slug, title, content_md, status::text AS status,
               published_at, author_id, created_at, updated_at
        FROM pages
        WHERE slug = $1 AND deleted_at IS NULL
        ",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(page_row))
}

/// 页面列表。`include_drafts` 为假时只返回已发布。
///
/// # Errors
/// 数据库错误。
pub async fn list_pages(
    pool: &PgPool,
    include_drafts: bool,
    status: Option<&str>,
    after: Option<(bool, Timestamp, Uuid)>,
    limit: i64,
) -> Result<Vec<PageRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT id, slug::text AS slug, title, content_md, status::text AS status,
               published_at, author_id, created_at, updated_at
        FROM pages
        WHERE deleted_at IS NULL
          AND ($1::boolean OR status = 'published')
          AND ($2::text IS NULL OR status::text = $2::text)
        AND ($3::boolean IS NULL OR (published_at IS NOT NULL, COALESCE(published_at, created_at), id)
             < ($3, $4::timestamptz, $5::uuid))
        ORDER BY (published_at IS NOT NULL) DESC, COALESCE(published_at, created_at) DESC, id DESC
        LIMIT $6
        ",
    )
    .bind(include_drafts)
    .bind(status)
    .bind(after.map(|(published, _, _)| published))
    .bind(after.map(|(_, time, _)| time))
    .bind(after.map(|(_, _, id)| id))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(page_row).collect())
}

/// 新建页面，默认草稿。
///
/// # Errors
/// 数据库错误或 slug 冲突。
pub async fn insert_page(
    conn: &mut PgConnection,
    slug: &str,
    title: &str,
    content_md: &str,
    author_id: Uuid,
) -> Result<Uuid, RepoError> {
    let id: Uuid = sqlx::query_scalar(
        r"
        INSERT INTO pages (slug, title, content_md, author_id)
        VALUES ($1, $2, $3, $4)
        RETURNING id
        ",
    )
    .bind(slug)
    .bind(title)
    .bind(content_md)
    .bind(author_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(id)
}

/// 更新页面正文。`publish` 为 `Some(true)` 时发布，`Some(false)` 时退回草稿。
///
/// # Errors
/// 数据库错误。
pub async fn update_page(
    conn: &mut PgConnection,
    id: Uuid,
    slug: &str,
    title: &str,
    content_md: &str,
    publish: Option<bool>,
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE pages
        SET slug = $2,
            title = $3,
            content_md = $4,
            status = CASE
                WHEN $5::boolean IS NULL THEN status
                WHEN $5::boolean THEN 'published'::content_status
                ELSE 'draft'::content_status
            END,
            published_at = CASE
                WHEN $5::boolean IS NULL THEN published_at
                WHEN $5::boolean THEN COALESCE(published_at, now())
                ELSE NULL
            END
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .bind(slug)
    .bind(title)
    .bind(content_md)
    .bind(publish)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 软删除页面。
///
/// # Errors
/// 数据库错误。
pub async fn delete_page(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE pages SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 记录旧 slug。
///
/// # Errors
/// 数据库错误。
pub async fn remember_slug(
    conn: &mut PgConnection,
    resource_type: &str,
    old_slug: &str,
    resource_id: Uuid,
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        INSERT INTO slug_history (resource_type, old_slug, resource_id)
        VALUES ($1, $2, $3)
        ON CONFLICT (resource_type, old_slug) DO UPDATE SET resource_id = EXCLUDED.resource_id, changed_at = now()
        ",
    )
    .bind(resource_type)
    .bind(old_slug)
    .bind(resource_id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 页面旧 slug → 当前 slug。
///
/// # Errors
/// 数据库错误。
pub async fn page_slug_redirect(
    pool: &PgPool,
    old_slug: &str,
) -> Result<Option<String>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT p.slug::text AS slug
        FROM slug_history h
        JOIN pages p ON p.id = h.resource_id AND p.deleted_at IS NULL
        WHERE h.resource_type = 'page' AND h.old_slug = $1 AND p.status = 'published'
        ",
    )
    .bind(old_slug)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.map(|r| r.get("slug")))
}
