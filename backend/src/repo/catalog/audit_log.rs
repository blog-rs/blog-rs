use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::repo::{RepoError, map_sqlx};

/// 审计行。
#[derive(Debug, Clone)]
pub struct AuditRow {
    /// 主键。
    pub id: i64,
    /// 操作者。
    pub actor_id: Option<Uuid>,
    /// 动作。
    pub action: String,
    /// 目标类型。
    pub target_type: String,
    /// 目标 id。
    pub target_id: Option<String>,
    /// 变更前。
    pub before: Option<Value>,
    /// 变更后。
    pub after: Option<Value>,
    /// IP 文本。
    pub ip: Option<String>,
    /// 请求 id。
    pub request_id: Option<String>,
    /// 时间。
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct AuditFilter {
    pub actor_id: Option<Uuid>,
    pub action: Option<String>,
    pub target_type: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
}

/// 审计列表。
///
/// # Errors
/// 数据库错误。
pub async fn list_audit(
    pool: &PgPool,
    filter: &AuditFilter,
    limit: i64,
    after: Option<(DateTime<Utc>, i64)>,
) -> Result<Vec<AuditRow>, RepoError> {
    let rows = sqlx::query(
        r"
        SELECT id, actor_id, action, target_type, target_id, before, after,
               ip::text AS ip, request_id, created_at
        FROM audit_logs
        WHERE ($2::timestamptz IS NULL OR (created_at, id) < ($2, $3))
          AND ($4::uuid IS NULL OR actor_id = $4)
          AND ($5::text IS NULL OR action = $5)
          AND ($6::text IS NULL OR target_type = $6)
          AND ($7::timestamptz IS NULL OR created_at >= $7)
          AND ($8::timestamptz IS NULL OR created_at <= $8)
        ORDER BY created_at DESC, id DESC
        LIMIT $1
        ",
    )
    .bind(limit)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id))
    .bind(filter.actor_id)
    .bind(&filter.action)
    .bind(&filter.target_type)
    .bind(filter.from)
    .bind(filter.to)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|row| AuditRow {
            id: row.get("id"),
            actor_id: row.get("actor_id"),
            action: row.get("action"),
            target_type: row.get("target_type"),
            target_id: row.get("target_id"),
            before: row.get("before"),
            after: row.get("after"),
            ip: row.get("ip"),
            request_id: row.get("request_id"),
            created_at: row.get("created_at"),
        })
        .collect())
}
