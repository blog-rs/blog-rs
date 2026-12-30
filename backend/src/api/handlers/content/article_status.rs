use super::{Peer, actor_of, article_data, articles};
use crate::api::dto::responses as wire;
use crate::api::json;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::service::articles::{Actor, ArticleService};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use jiff_sqlx::Timestamp;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[doc = concat!(
    "Article lifecycle transition and optional publication time. See [`",
    stringify!(update_article_status),
    "`]."
)]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ArticleStatusBody {
    /// Target lifecycle state: `published`, `archived`, `scheduled`, `approved`, or `rejected`.
    pub status: String,
    /// For review actions, only act if this is still the current state.
    /// A stale review receives 409 without a successful audit event.
    pub expected_status: Option<String>,
    /// Required when `status` is `scheduled` (RFC 3339 with explicit offset).
    pub publish_at: Option<Timestamp>,
}

/// `PUT /api/v1/articles/{id}/status`
#[utoipa::path(
    put,
    path = "/api/v1/articles/{id}/status",
    tag = "articles",
    summary = "Transition an article lifecycle status",
    params(("id" = Uuid, Path, description = "Article id")),
    request_body = ArticleStatusBody,
    responses(
        (status = 200, description = "Status transitioned", body = wire::ApiResponse<wire::ArticleTransition>),
        (status = 409, description = "Invalid state transition", body = crate::error::ProblemDetails),
        (status = 422, description = "Validation failed")
    )
)]
pub async fn update_article_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    peer: Peer,
    Path(id): Path<Uuid>,
    Json(body): Json<ArticleStatusBody>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let actor = actor_of(&user, &headers, &state, peer);
    transition(&articles(&state), &actor, &user, id, body)
        .await
        .map(json::ok)
        .into_response()
}

async fn transition(
    svc: &ArticleService,
    actor: &Actor,
    user: &CurrentUser,
    id: Uuid,
    body: ArticleStatusBody,
) -> Result<serde_json::Value, AppError> {
    let status = match body.status.as_str() {
        "published" => {
            if user.user.email_verified_at.is_none() {
                return Err(AppError::EmailVerificationRequired);
            }
            svc.publish(actor, id)
                .await
                .map_err(article_data::map_article)?;
            "published"
        }
        "archived" => {
            svc.archive(actor, id)
                .await
                .map_err(article_data::map_article)?;
            "archived"
        }
        "approved" | "rejected" => {
            user.require_admin()?;
            let updated = svc
                .review(
                    actor,
                    id,
                    body.status == "approved",
                    body.expected_status.as_deref(),
                )
                .await
                .map_err(article_data::map_article)?;
            return Ok(json!({ "status": updated }));
        }
        "scheduled" => {
            let publish_at = body.publish_at.ok_or_else(|| {
                AppError::Validation(vec![FieldError {
                    field: "publish_at".to_owned(),
                    message: "publish_at is required when status is scheduled".to_owned(),
                }])
            })?;
            svc.schedule(actor, id, publish_at)
                .await
                .map_err(article_data::map_article)?;
            return Ok(json!({ "status": "scheduled", "publish_at": publish_at }));
        }
        _ => {
            return Err(AppError::Validation(vec![FieldError {
                field: "status".to_owned(),
                message: "must be one of: published, archived, scheduled, approved, rejected"
                    .to_owned(),
            }]));
        }
    };
    Ok(json!({"status":status}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_publication_requires_an_explicit_offset() {
        let body = |at: &str| {
            serde_json::from_value::<ArticleStatusBody>(json!({
                "status": "scheduled",
                "publish_at": at,
            }))
        };
        assert!(body("2026-01-01T00:00:00").is_err());
        assert!(body("2026-01-01T00:00:00Z").is_ok());
        assert!(body("2026-01-01T00:00:00+08:00").is_ok());
    }
}
