use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 媒体行。
#[derive(Debug, Clone)]
pub struct MediaRow {
    /// 主键。
    pub id: Uuid,
    /// 上传者。
    pub owner_id: Uuid,
    /// `local` 或 `s3`。
    pub storage_backend: String,
    /// 存储键。
    pub object_key: String,
    /// 类型。
    pub mime: String,
    /// 字节数。
    pub size_bytes: i32,
    /// 宽。
    pub width: i32,
    /// 高。
    pub height: i32,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
}

fn media_row(row: &sqlx::postgres::PgRow) -> MediaRow {
    MediaRow {
        id: row.get("id"),
        owner_id: row.get("owner_id"),
        storage_backend: row.get("storage_backend"),
        object_key: row.get("object_key"),
        mime: row.get("mime"),
        size_bytes: row.get("size_bytes"),
        width: row.get("width"),
        height: row.get("height"),
        created_at: row.get("created_at"),
    }
}

/// 媒体列表。
///
/// # Errors
/// 数据库错误。
pub async fn list_media(
    pool: &PgPool,
    limit: i64,
    after: Option<(DateTime<Utc>, Uuid)>,
) -> Result<Vec<MediaRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT id, owner_id, storage_backend, object_key, mime, size_bytes, width, height, created_at
        FROM media
        WHERE deleted_at IS NULL
          AND ($2::timestamptz IS NULL OR (created_at, id) < ($2, $3))
        ORDER BY created_at DESC, id DESC
        LIMIT $1
        ",
    )
    .bind(limit)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id))
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(media_row).collect())
}

/// 按 id 取媒体。
///
/// # Errors
/// 数据库错误。
pub async fn find_media(pool: &PgPool, id: Uuid) -> Result<Option<MediaRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT id, owner_id, storage_backend, object_key, mime, size_bytes, width, height, created_at
        FROM media
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.as_ref().map(media_row))
}

/// 写入媒体记录。
///
/// # Errors
/// 数据库错误。
#[allow(clippy::too_many_arguments)]
pub async fn insert_media(
    conn: &mut PgConnection,
    id: Uuid,
    owner_id: Uuid,
    object_key: &str,
    sha256: &[u8],
    mime: &str,
    size_bytes: i32,
    width: i32,
    height: i32,
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        INSERT INTO media (id, owner_id, storage_backend, object_key, sha256, mime, size_bytes, width, height)
        VALUES ($1, $2, 'local', $3, $4, $5, $6, $7, $8)
        ",
    )
    .bind(id)
    .bind(owner_id)
    .bind(object_key)
    .bind(sha256)
    .bind(mime)
    .bind(size_bytes)
    .bind(width)
    .bind(height)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 软删除媒体。
///
/// # Errors
/// 数据库错误。
pub async fn delete_media(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE media SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}
