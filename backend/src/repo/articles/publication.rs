use jiff_sqlx::Timestamp;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// Lock the state and owner for a publication or archive decision.
///
/// # Errors
/// Returns database errors.
pub async fn lock_transition(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Option<(Uuid, String)>, RepoError> {
    // Bring a due row in line with article_reads before checking transitions.
    sqlx::query(
        "UPDATE articles SET status = 'published', published_at = publish_at, publish_at = NULL
         WHERE id = $1 AND deleted_at IS NULL AND status = 'scheduled' AND publish_at <= now()",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    sqlx::query_as(
        "SELECT author_id, status::text FROM articles
         WHERE id = $1 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(map_sqlx)
}

/// 发布（草稿/定时 → 已发布）。幂等。
///
/// # Errors
/// 数据库错误。
pub async fn publish(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE articles
        SET status = 'published',
            published_at = LEAST(COALESCE(published_at, publish_at), now()),
            publish_at = NULL
        WHERE id = $1 AND deleted_at IS NULL AND status NOT IN ('published', 'pending')
        ",
    )
    .bind(id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 归档（已发布 → 已归档）。幂等。
///
/// # Errors
/// 数据库错误。
pub async fn archive(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE articles
        SET status = 'archived', publish_at = NULL
        WHERE id = $1 AND deleted_at IS NULL AND status = 'published'
        ",
    )
    .bind(id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 审批通过：`pending` / `draft` → `published`。
///
/// # Errors
/// 数据库错误。
pub async fn approve(conn: &mut PgConnection, id: Uuid) -> Result<Option<String>, RepoError> {
    sqlx::query_scalar(
        r"
        UPDATE articles
        SET status = 'published',
            published_at = COALESCE(published_at, publish_at, now()),
            publish_at = NULL
        WHERE id = $1 AND deleted_at IS NULL AND status IN ('pending', 'draft')
        RETURNING status::text
        ",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(map_sqlx)
}

/// 审批拒绝：`pending` → `draft`（作者可继续修改后重新提交）。
///
/// # Errors
/// 数据库错误。
pub async fn reject(conn: &mut PgConnection, id: Uuid) -> Result<Option<String>, RepoError> {
    sqlx::query_scalar(
        r"
        UPDATE articles
        SET status = 'draft', publish_at = NULL, published_at = NULL
        WHERE id = $1 AND deleted_at IS NULL AND status = 'pending'
        RETURNING status::text
        ",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(map_sqlx)
}

/// 设定定时发布（草稿 → 定时）。取消定时用 [`cancel_schedule`]。
///
/// # Errors
/// 数据库错误。
pub async fn schedule(
    conn: &mut PgConnection,
    id: Uuid,
    publish_at: Timestamp,
) -> Result<bool, RepoError> {
    sqlx::query(
        r"
        UPDATE articles
        SET status = 'scheduled', publish_at = $2
        WHERE id = $1 AND deleted_at IS NULL AND status IN ('draft', 'scheduled') AND $2 > now()
        ",
    )
    .bind(id)
    .bind(publish_at)
    .execute(conn)
    .await
    .map(|result| result.rows_affected() == 1)
    .map_err(map_sqlx)
}

/// 取消定时（定时 → 草稿）。
///
/// # Errors
/// 数据库错误。
pub async fn cancel_schedule(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE articles
        SET status = 'draft', publish_at = NULL
        WHERE id = $1 AND deleted_at IS NULL AND status = 'scheduled'
        ",
    )
    .bind(id)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 软删除。
///
/// # Errors
/// 数据库错误。
pub async fn soft_delete(conn: &mut PgConnection, id: Uuid) -> Result<(), RepoError> {
    sqlx::query("UPDATE articles SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .execute(conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 调度器：把到点的定时文章转成已发布，返回受影响的行数与 id 列表。
///
/// 幂等：条件里带 `status = 'scheduled' AND publish_at <= now()`，
/// 因此停机期间错过的文章会在重启后第一次扫描时被补发。
///
/// # Errors
/// 数据库错误。
pub async fn publish_due(pool: &PgPool) -> Result<Vec<Uuid>, RepoError> {
    let rows = sqlx::query(
        r"
        UPDATE articles
        SET status = 'published',
            published_at = publish_at,
            publish_at = NULL
        WHERE status = 'scheduled' AND deleted_at IS NULL AND publish_at <= now()
        RETURNING id
        ",
    )
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;

    Ok(rows.iter().map(|r| r.get("id")).collect())
}
