use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 评论行。
#[derive(Debug, Clone)]
pub struct CommentRow {
    /// 主键。
    pub id: Uuid,
    /// 文章。
    pub article_id: Uuid,
    /// 作者。
    pub user_id: Uuid,
    /// 父评论。
    pub parent_id: Option<Uuid>,
    /// 深度 0 或 1。
    pub depth: i16,
    /// Markdown。
    pub content_md: String,
    /// 数据库状态。
    pub status: String,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
}

fn comment_row(row: &sqlx::postgres::PgRow) -> CommentRow {
    CommentRow {
        id: row.get("id"),
        article_id: row.get("article_id"),
        user_id: row.get("user_id"),
        parent_id: row.get("parent_id"),
        depth: row.get("depth"),
        content_md: row.get("content_md"),
        status: row.get("status"),
        created_at: row.get("created_at"),
    }
}

/// 某篇文章的可见评论，含当前用户自己的待审评论。版主可查看审核状态。
///
/// # Errors
/// 数据库错误。
pub async fn list_comments(
    pool: &PgPool,
    article_id: Uuid,
    include_non_visible: bool,
    viewer: Option<Uuid>,
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> Result<Vec<CommentRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT c.id, c.article_id, c.user_id, c.parent_id, c.depth, c.content_md,
               c.status::text AS status, c.created_at
        FROM comments c
        WHERE c.article_id = $1 AND c.deleted_at IS NULL
          AND ($2::boolean OR c.status = 'visible' OR (c.status = 'pending' AND c.user_id = $3))
          AND ($2::boolean OR c.parent_id IS NULL OR EXISTS (
              SELECT 1 FROM comments parent
              WHERE parent.id = c.parent_id AND parent.deleted_at IS NULL AND parent.status = 'visible'
          ))
          AND ($4::timestamptz IS NULL OR (c.created_at, c.id) > ($4, $5::uuid))
        ORDER BY c.created_at ASC, c.id ASC
        LIMIT $6
        ",
    )
    .bind(article_id)
    .bind(include_non_visible)
    .bind(viewer)
    .bind(after.map(|(date, _)| date))
    .bind(after.map(|(_, id)| id))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(comment_row).collect())
}

/// 全站待审队列。
///
/// # Errors
/// 数据库错误。
pub async fn list_pending_comments(
    pool: &PgPool,
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> Result<Vec<CommentRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT id, article_id, user_id, parent_id, depth, content_md,
               status::text AS status, created_at
        FROM comments
        WHERE deleted_at IS NULL AND status = 'pending'
          AND ($1::timestamptz IS NULL OR (created_at, id) > ($1, $2::uuid))
        ORDER BY created_at ASC, id ASC
        LIMIT $3
        ",
    )
    .bind(after.map(|(time, _)| time))
    .bind(after.map(|(_, id)| id))
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(comment_row).collect())
}

/// 按 id 取评论。
///
/// # Errors
/// 数据库错误。
pub async fn find_comment<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    id: Uuid,
) -> Result<Option<CommentRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT id, article_id, user_id, parent_id, depth, content_md,
               status::text AS status, created_at
        FROM comments
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(comment_row))
}

/// 插入评论。
///
/// # Errors
/// 数据库错误。
pub async fn insert_comment(
    conn: &mut PgConnection,
    article_id: Uuid,
    user_id: Uuid,
    parent_id: Option<Uuid>,
    depth: i16,
    content_md: &str,
    status: &str,
) -> Result<CommentRow, RepoError> {
    let row = sqlx::query(
        r"
        INSERT INTO comments (article_id, user_id, parent_id, depth, content_md, status)
        VALUES ($1, $2, $3, $4, $5, $6::comment_status)
        RETURNING id, article_id, user_id, parent_id, depth, content_md,
                  status::text AS status, created_at
        ",
    )
    .bind(article_id)
    .bind(user_id)
    .bind(parent_id)
    .bind(depth)
    .bind(content_md)
    .bind(status)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(comment_row(&row))
}

/// 改评论状态。返回是否确实更新了一行。
///
/// # Errors
/// 数据库错误。
pub async fn set_comment_status(
    conn: &mut PgConnection,
    id: Uuid,
    status: &str,
) -> Result<bool, RepoError> {
    let result = sqlx::query(
        "UPDATE comments SET status = $2::comment_status WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .bind(status)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(result.rows_affected() == 1)
}

/// 软删除评论。
///
/// # Errors
/// 数据库错误。
pub async fn delete_comment(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE comments SET deleted_at = now(), status = 'deleted' WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}
