use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 改 slug，并把旧值记入 `slug_history`（供 301 使用）。
///
/// # Errors
/// 数据库错误或 slug 冲突。
pub async fn change_slug(
    conn: &mut PgConnection,
    id: Uuid,
    old_slug: &str,
    new_slug: &str,
) -> Result<(), RepoError> {
    sqlx::query("UPDATE articles SET slug = $2 WHERE id = $1")
        .bind(id)
        .bind(new_slug)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;

    sqlx::query(
        r"
        INSERT INTO slug_history (resource_type, old_slug, resource_id)
        VALUES ('article', $1, $2)
        ON CONFLICT (resource_type, old_slug) DO UPDATE
            SET resource_id = EXCLUDED.resource_id, changed_at = now()
        ",
    )
    .bind(old_slug)
    .bind(id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;

    Ok(())
}

/// 按 `slug_history` 查找重定向目标。
///
/// # Errors
/// 数据库错误。
pub async fn lookup_slug_history(
    pool: &PgPool,
    old_slug: &str,
) -> Result<Option<String>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT a.slug::text AS slug
        FROM slug_history h
        JOIN articles a ON a.id = h.resource_id AND a.deleted_at IS NULL
        WHERE h.resource_type = 'article' AND h.old_slug = $1
        ",
    )
    .bind(old_slug)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.map(|r| r.get("slug")))
}
