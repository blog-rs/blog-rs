use jiff_sqlx::Timestamp;
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 告警行。
#[derive(Debug, Clone)]
pub struct AlertRow {
    /// 主键。
    pub id: i64,
    /// `warning` 或 `critical`。
    pub severity: String,
    /// 种类。
    pub kind: String,
    /// 标题。
    pub subject: String,
    /// 正文。
    pub message: String,
    /// 附加信息。
    pub details: Value,
    /// 创建时间。
    pub created_at: Timestamp,
    /// 确认时间。
    pub acknowledged_at: Option<Timestamp>,
    /// 确认人。
    pub acknowledged_by: Option<Uuid>,
}

/// 仅保留非 EOL 接口。旧 EOL 记录留作归档，不能再查看或确认。
///
/// # Errors
/// 数据库错误。
pub async fn list_alerts(
    pool: &PgPool,
    limit: i64,
    after: Option<(Timestamp, i64)>,
    resolved: Option<bool>,
) -> Result<Vec<AlertRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT id, severity, kind, subject, message, details, created_at, acknowledged_at, acknowledged_by
        FROM alerts
        WHERE kind <> 'eol' AND ($2::timestamptz IS NULL OR (created_at, id) < ($2, $3))
          AND ($4::boolean IS NULL OR (acknowledged_at IS NOT NULL) = $4)
        ORDER BY created_at DESC, id DESC
        LIMIT $1
        ",
    )
    .bind(limit)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id))
    .bind(resolved)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|row| AlertRow {
            id: row.get("id"),
            severity: row.get("severity"),
            kind: row.get("kind"),
            subject: row.get("subject"),
            message: row.get("message"),
            details: row.get("details"),
            created_at: row.get("created_at"),
            acknowledged_at: row.get("acknowledged_at"),
            acknowledged_by: row.get("acknowledged_by"),
        })
        .collect())
}

/// 确认告警。已确认的再次调用保持原确认人。
///
/// # Errors
/// 数据库错误。
pub async fn ack_alert(conn: &mut PgConnection, id: i64, user_id: Uuid) -> Result<u64, RepoError> {
    let result = sqlx::query(
        r"
        UPDATE alerts
        SET acknowledged_at = now(), acknowledged_by = $2
        WHERE id = $1 AND kind <> 'eol' AND acknowledged_at IS NULL
        ",
    )
    .bind(id)
    .bind(user_id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(result.rows_affected())
}
