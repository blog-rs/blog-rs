use super::{LimitQuery, finish_page};
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::{AppError, FieldError};
use crate::repo::catalog;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

/// `GET /api/v1/alerts`
#[utoipa::path(
    get,
    path = "/api/v1/alerts",
    tag = "alerts",
    params(
        ("page_size" = Option<i64>, Query, description = "1–100, default and cap from site settings"),
        ("cursor" = Option<String>, Query, description = "Cursor from the previous page"),
        ("sort" = Option<String>, Query, description = "Supported order: created_at:desc"),
        ("resolved" = Option<bool>, Query, description = "Filter by acknowledgement")
    ),
    responses((status = 200, description = "Non-EOL alerts", body = wire::Paged<wire::AlertData>))
)]
pub async fn list_alerts(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<LimitQuery>,
) -> Response {
    if let Err(error) = user.require_admin() {
        return error.into_response();
    }
    let (limit, after) = match query.page(&state).await {
        Ok(page) => page,
        Err(error) => return error.into_response(),
    };
    match catalog::list_alerts(state.db(), limit + 1, after, query.resolved).await {
        Ok(mut rows) => {
            let meta = finish_page(&mut rows, limit, |row| {
                format!("{}:{}", row.created_at.to_jiff().as_microsecond(), row.id)
            });
            let items: Vec<_> = rows
                .into_iter()
                .map(|row| {
                    json!({
                        "id": row.id,
                        "severity": row.severity,
                        "kind": row.kind,
                        "subject": row.subject,
                        "message": row.message,
                        "details": row.details,
                        "created_at": row.created_at,
                        "acknowledged_at": row.acknowledged_at,
                        "acknowledged_by": row.acknowledged_by,
                    })
                })
                .collect();
            json::ok_with_meta(items, meta).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

#[doc = concat!(
    "Acknowledgement of a single alert. See [`",
    stringify!(ack_alert),
    "`]."
)]
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
pub struct AlertPatchBody {
    /// Set to `true` to acknowledge the alert.
    #[serde(default = "default_true")]
    pub acknowledged: bool,
}

const fn default_true() -> bool {
    true
}

/// `PATCH /api/v1/alerts/{id}`
#[utoipa::path(
    patch,
    path = "/api/v1/alerts/{id}",
    tag = "alerts",
    summary = "Acknowledge a non-EOL alert",
    params(("id" = i64, Path, description = "Alert id")),
    request_body = Option<AlertPatchBody>,
    responses((status = 200, description = "Acknowledged", body = wire::ApiResponse<wire::Acknowledgment>), (status = 422, description = "Validation failed"))
)]
pub async fn ack_alert(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<i64>,
    body: Option<Json<AlertPatchBody>>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = user.require_admin() {
        return error.into_response();
    }
    if let Some(Json(patch)) = body
        && !patch.acknowledged
    {
        return AppError::Validation(vec![FieldError {
            field: "acknowledged".to_owned(),
            message: "alerts can only be acknowledged (`acknowledged: true`)".to_owned(),
        }])
        .into_response();
    }
    if let Err(error) = acknowledge(&state, id, user.user.id).await {
        return error.into_response();
    }
    json::ok(json!({ "id": id, "acknowledged": true })).into_response()
}

async fn acknowledge(state: &AppState, id: i64, user_id: Uuid) -> Result<(), AppError> {
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    let affected = catalog::ack_alert(&mut tx, id, user_id)
        .await
        .map_err(handlers::internal)?;
    if affected == 0 {
        // 已经确认过，或 id 不存在。
        tx.commit()
            .await
            .map_err(|_| AppError::Internal(anyhow::anyhow!("commit failed")))?;
        return Err(AppError::NotFound);
    }
    tx.commit().await.map_err(handlers::internal)
}
