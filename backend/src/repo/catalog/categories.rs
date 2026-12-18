use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 分类行。
#[derive(Debug, Clone)]
pub struct CategoryRow {
    /// 主键。
    pub id: Uuid,
    /// slug。
    pub slug: String,
    /// 名称。
    pub name: String,
    /// 描述。
    pub description: String,
    /// 拥有者。
    pub owner_id: Uuid,
    /// 父分类。
    pub parent_id: Option<Uuid>,
    /// 已发布文章数。
    pub article_count: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

fn category_row(row: &sqlx::postgres::PgRow) -> CategoryRow {
    CategoryRow {
        id: row.get("id"),
        slug: row.get("slug"),
        name: row.get("name"),
        description: row.get("description"),
        owner_id: row.get("owner_id"),
        parent_id: row.get("parent_id"),
        article_count: row.get("article_count"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

/// 分类列表，按名称排序。
///
/// # Errors
/// 数据库错误。
pub async fn list_categories(
    pool: &PgPool,
    after: Option<(&str, Uuid)>,
    limit: i64,
) -> Result<Vec<CategoryRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT c.id, c.slug::text AS slug, c.name, c.description, c.owner_id, c.parent_id,
               c.created_at, c.updated_at,
               (SELECT count(*)::bigint FROM articles a
                 WHERE a.category_id = c.id AND a.deleted_at IS NULL AND a.status = 'published')
                 AS article_count
        FROM categories c
        WHERE c.deleted_at IS NULL
          AND ($1::text IS NULL OR (c.name, c.id) > ($1, $2::uuid))
        ORDER BY c.name ASC, c.id ASC
        LIMIT $3
        ",
    )
    .bind(after.map(|(name, _)| name))
    .bind(after.map(|(_, id)| id))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(category_row).collect())
}

/// Returns the lightweight category references used by articles.
///
/// # Errors
/// Database errors.
pub async fn category_refs<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    ids: &[Uuid],
) -> Result<Vec<(Uuid, Value)>, RepoError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_as(
        "SELECT id, jsonb_build_object('id', id, 'slug', slug::text, 'name', name)
         FROM categories WHERE id = ANY($1) AND deleted_at IS NULL",
    )
    .bind(ids)
    .fetch_all(executor)
    .await
    .map_err(map_sqlx)
}

/// 共享锁保证文章写入期间分类不会被删除。
///
/// # Errors
/// 数据库错误。
pub async fn lock_category(conn: &mut PgConnection, id: Uuid) -> Result<bool, RepoError> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM categories WHERE id = $1 AND deleted_at IS NULL FOR SHARE",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map(|row| row.is_some())
    .map_err(map_sqlx)
}

/// Find an active category by id.
pub async fn find_category(pool: &PgPool, id: Uuid) -> Result<Option<CategoryRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT c.id, c.slug::text AS slug, c.name, c.description, c.owner_id, c.parent_id,
               c.created_at, c.updated_at,
               (SELECT count(*)::bigint FROM articles a
                 WHERE a.category_id = c.id AND a.deleted_at IS NULL AND a.status = 'published')
                 AS article_count
        FROM categories c
        WHERE c.id = $1 AND c.deleted_at IS NULL
        ",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.as_ref().map(category_row))
}

/// 按 slug 取分类。
///
/// # Errors
/// 数据库错误。
pub async fn find_category_by_slug(
    pool: &PgPool,
    slug: &str,
) -> Result<Option<CategoryRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT c.id, c.slug::text AS slug, c.name, c.description, c.owner_id, c.parent_id,
               c.created_at, c.updated_at,
               (SELECT count(*)::bigint FROM articles a
                 WHERE a.category_id = c.id AND a.deleted_at IS NULL AND a.status = 'published')
                 AS article_count
        FROM categories c
        WHERE c.slug = $1 AND c.deleted_at IS NULL
        ",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.as_ref().map(category_row))
}

/// 新建分类。
///
/// # Errors
/// 数据库错误或 slug 冲突。
pub async fn insert_category(
    conn: &mut PgConnection,
    slug: &str,
    name: &str,
    description: &str,
    owner_id: Uuid,
    parent_id: Option<Uuid>,
) -> Result<Uuid, RepoError> {
    let id: Uuid = sqlx::query_scalar(
        r"
        INSERT INTO categories (slug, name, description, owner_id, parent_id)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        ",
    )
    .bind(slug)
    .bind(name)
    .bind(description)
    .bind(owner_id)
    .bind(parent_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(id)
}

/// 更新分类。
///
/// # Errors
/// 数据库错误。
pub async fn update_category(
    conn: &mut PgConnection,
    id: Uuid,
    slug: &str,
    name: &str,
    description: &str,
    parent_id: Option<Uuid>,
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE categories
        SET slug = $2, name = $3, description = $4, parent_id = $5
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .bind(slug)
    .bind(name)
    .bind(description)
    .bind(parent_id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 软删除分类。文章的 `category_id` 由外键 `ON DELETE SET NULL` 只在硬删时生效，
/// 软删时这里显式摘掉引用，避免列表还挂着一个已删除分类。
///
/// # Errors
/// 数据库错误。
pub async fn delete_category(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE articles SET category_id = NULL WHERE category_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    sqlx::query("UPDATE categories SET parent_id = NULL WHERE parent_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    sqlx::query("UPDATE categories SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}
