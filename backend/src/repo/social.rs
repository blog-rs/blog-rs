//! 点赞与收藏。重复 PUT 是幂等的，删除不存在的记录也成功。

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use super::{RepoError, map_sqlx};

/// 点赞。已取消的记录会复活，重复调用不报冲突。
///
/// # Errors
/// 数据库错误。
pub async fn put_like(pool: &PgPool, user_id: Uuid, article_id: Uuid) -> Result<i64, RepoError> {
    sqlx::query(
        r"
        UPDATE likes SET deleted_at = NULL
        WHERE user_id = $1 AND article_id = $2 AND deleted_at IS NOT NULL
        ",
    )
    .bind(user_id)
    .bind(article_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    sqlx::query(
        r"
        INSERT INTO likes (user_id, article_id)
        SELECT $1, $2
        WHERE NOT EXISTS (
            SELECT 1 FROM likes WHERE user_id = $1 AND article_id = $2 AND deleted_at IS NULL
        )
        ",
    )
    .bind(user_id)
    .bind(article_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    count_likes(pool, article_id).await
}

/// 取消点赞。
///
/// # Errors
/// 数据库错误。
pub async fn delete_like(pool: &PgPool, user_id: Uuid, article_id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE likes SET deleted_at = now() WHERE user_id = $1 AND article_id = $2 AND deleted_at IS NULL",
    )
    .bind(user_id)
    .bind(article_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 当前点赞数。
///
/// # Errors
/// 数据库错误。
pub async fn count_likes(pool: &PgPool, article_id: Uuid) -> Result<i64, RepoError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM likes WHERE article_id = $1 AND deleted_at IS NULL",
    )
    .bind(article_id)
    .fetch_one(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(count)
}

/// 收藏，语义与点赞相同。
///
/// # Errors
/// 数据库错误。
pub async fn put_bookmark(pool: &PgPool, user_id: Uuid, article_id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE bookmarks SET deleted_at = NULL
        WHERE user_id = $1 AND article_id = $2 AND deleted_at IS NOT NULL
        ",
    )
    .bind(user_id)
    .bind(article_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    sqlx::query(
        r"
        INSERT INTO bookmarks (user_id, article_id)
        SELECT $1, $2
        WHERE NOT EXISTS (
            SELECT 1 FROM bookmarks WHERE user_id = $1 AND article_id = $2 AND deleted_at IS NULL
        )
        ",
    )
    .bind(user_id)
    .bind(article_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 取消收藏。
///
/// # Errors
/// 数据库错误。
pub async fn delete_bookmark(
    pool: &PgPool,
    user_id: Uuid,
    article_id: Uuid,
) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE bookmarks SET deleted_at = now() WHERE user_id = $1 AND article_id = $2 AND deleted_at IS NULL",
    )
    .bind(user_id)
    .bind(article_id)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// A bookmark and its stable position in the owner's list.
#[derive(sqlx::FromRow)]
pub struct BookmarkRow {
    /// Bookmark identifier.
    pub id: Uuid,
    /// Article saved by this bookmark.
    pub article_id: Uuid,
    /// Ordering timestamp.
    pub created_at: DateTime<Utc>,
}

/// 我的收藏，新的在前。
///
/// # Errors
/// 数据库错误。
pub async fn list_bookmarks(
    pool: &PgPool,
    user_id: Uuid,
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> Result<Vec<BookmarkRow>, RepoError> {
    let (after_time, after_id) = after.unzip();
    sqlx::query_as(
        r"
        SELECT id, article_id, created_at FROM bookmarks
        WHERE user_id = $1 AND deleted_at IS NULL
          AND ($2::timestamptz IS NULL OR (created_at, id) < ($2, $3))
        ORDER BY created_at DESC, id DESC
        LIMIT $4
        ",
    )
    .bind(user_id)
    .bind(after_time)
    .bind(after_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)
}
