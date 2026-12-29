use super::{LimitQuery, authorization, finish_page};
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::json;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::error::AppError;
use crate::repo::catalog;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// `GET /api/v1/audit-logs`
#[utoipa::path(
    get,
    path = "/api/v1/audit-logs",
    tag = "audit",
    params(
        ("actor_id" = Option<Uuid>, Query, description = "Exact actor id"),
        ("action" = Option<String>, Query, description = "Exact action"),
        ("target_type" = Option<String>, Query, description = "Exact target type"),
        ("from" = Option<Timestamp>, Query, description = "Inclusive lower bound"),
        ("to" = Option<Timestamp>, Query, description = "Inclusive upper bound"),
        ("page_size" = Option<i64>, Query, description = "1–100, default and cap from site settings"),
        ("cursor" = Option<String>, Query, description = "Cursor from the previous page"),
        ("sort" = Option<String>, Query, description = "Supported order: created_at:desc")
    ),
    responses((status = 200, description = "Audit log", body = wire::Paged<wire::AuditRecord>))
)]
pub async fn list_audit(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<LimitQuery>,
    Query(filter): Query<catalog::AuditFilter>,
) -> Response {
    if let Err(error) = user.require_admin() {
        return error.into_response();
    }
    let (limit, after) = match query.page(&state).await {
        Ok(page) => page,
        Err(error) => return error.into_response(),
    };
    if matches!((filter.from, filter.to), (Some(from), Some(to)) if from > to) {
        return authorization::field_error("from", "must be at or before to").into_response();
    }
    match catalog::list_audit(state.db(), &filter, limit + 1, after).await {
        Ok(mut rows) => {
            let meta = finish_page(&mut rows, limit, |row| {
                format!("{}:{}", row.created_at.to_jiff().as_microsecond(), row.id)
            });
            let items: Vec<_> = rows
                .into_iter()
                .map(|row| {
                    json!({
                        "id": row.id,
                        "actor_id": row.actor_id,
                        "action": row.action,
                        "target_type": row.target_type,
                        "target_id": row.target_id,
                        "before": row.before,
                        "after": row.after,
                        "ip": row.ip,
                        "request_id": row.request_id,
                        "created_at": row.created_at,
                    })
                })
                .collect();
            json::ok_with_meta(items, meta).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}
