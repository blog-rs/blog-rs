use super::{pagination, resolve_article};
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::json;
use crate::api::middleware::auth::{CurrentUser, MaybeUser};
use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::perm::{Principal, Resource};
use crate::repo;
use crate::repo::articles::Cursor;
use crate::repo::catalog;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use jiff_sqlx::Timestamp;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

pub(super) fn comment_status_out(status: &str) -> &str {
    match status {
        "hidden" | "deleted" => "rejected",
        other => other,
    }
}

async fn present_comments(
    state: &AppState,
    rows: Vec<catalog::CommentRow>,
) -> Vec<serde_json::Value> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.user_id).collect();
    let authors = catalog::authors_by_ids(state.db(), &ids)
        .await
        .unwrap_or_default();
    let map: HashMap<Uuid, catalog::AuthorRef> = authors.into_iter().map(|a| (a.id, a)).collect();
    rows.into_iter()
        .map(|row| {
            let author = map.get(&row.user_id).map(|a| {
                json!({
                    "id": a.id,
                    "username": a.username,
                    "display_name": a.display_name,
                })
            });
            present_comment(row, author)
        })
        .collect()
}

pub(super) fn present_comment(
    row: catalog::CommentRow,
    author: Option<serde_json::Value>,
) -> serde_json::Value {
    json!({
        "id": row.id,
        "article_id": row.article_id,
        "parent_id": row.parent_id,
        "depth": row.depth,
        "content_md": row.content_md,
        "status": comment_status_out(&row.status),
        "author": author,
        "created_at": row.created_at,
    })
}

/// Pagination for comments on an article.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CommentListQuery {
    page_size: Option<i64>,
    cursor: Option<String>,
}

pub(super) fn can_moderate_comments(principal: &Principal) -> bool {
    principal.is_admin
}

fn can_read_article_comments(
    article: &repo::articles::ArticleRow,
    user: Option<&CurrentUser>,
) -> bool {
    article.is_publicly_visible()
        || user.is_some_and(|user| {
            user.principal
                .can_view_non_public(Resource::Post, article.author_id)
        })
}

/// `GET /api/v1/articles/{key}/comments`
#[utoipa::path(
    get,
    path = "/api/v1/articles/{key}/comments",
    tag = "comments",
    params(("key" = String, Path, description = "Article id or slug"), CommentListQuery),
    responses((status = 200, description = "Comments", body = wire::Paged<wire::CommentData>))
)]
pub async fn list_article_comments(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(key): Path<String>,
    Query(query): Query<CommentListQuery>,
) -> Response {
    let article = match resolve_article(state.db(), &key).await {
        Ok(Some(row)) if can_read_article_comments(&row, user.as_ref()) => row,
        Ok(_) => return AppError::NotFound.into_response(),
        Err(error) => return error.into_response(),
    };
    let include = user
        .as_ref()
        .is_some_and(|user| can_moderate_comments(&user.principal));
    let (after, limit) = match query.page(&state).await {
        Ok(page) => page,
        Err(error) => return error.into_response(),
    };
    let viewer = user.as_ref().map(|user| user.user.id);
    match catalog::list_comments(state.db(), article.id, include, viewer, after, limit + 1).await {
        Ok(mut rows) => {
            let next = pagination::next_cursor(&mut rows, limit, |row| {
                Cursor::from_timestamp(row.created_at, row.id).encode()
            });
            let items = present_comments(&state, rows).await;
            (
                [(header::CACHE_CONTROL, "private, no-store")],
                json::ok_with_meta(items, pagination::meta(limit, next)),
            )
                .into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

/// Pagination and status filter for the moderation queue.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ModerationCommentsQuery {
    page_size: Option<i64>,
    cursor: Option<String>,
    /// Filter by moderation status (currently supports `pending`).
    status: Option<String>,
}

/// `GET /api/v1/comments`
#[utoipa::path(
    get,
    path = "/api/v1/comments",
    tag = "comments",
    params(ModerationCommentsQuery),
    responses((status = 200, description = "Comments", body = wire::Paged<wire::CommentData>))
)]
pub async fn list_comments(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ModerationCommentsQuery>,
) -> Response {
    if let Err(error) = user.require_admin() {
        return error.into_response();
    }
    if let Some(status) = query.status.as_deref()
        && status != "pending"
    {
        return AppError::Validation(vec![FieldError {
            field: "status".to_owned(),
            message: "only `pending` is supported on the global comments queue".to_owned(),
        }])
        .into_response();
    }
    let limit = match pagination::page_size_of(&state, query.page_size).await {
        Ok(size) => size,
        Err(error) => return error.into_response(),
    };
    let after = match pagination::time_cursor(query.cursor.as_deref()) {
        Ok(after) => after,
        Err(error) => return error.into_response(),
    };
    match catalog::list_pending_comments(state.db(), after, limit + 1).await {
        Ok(mut rows) => {
            let next = pagination::next_cursor(&mut rows, limit, |row| {
                Cursor::from_timestamp(row.created_at, row.id).encode()
            });
            let items = present_comments(&state, rows).await;
            json::ok_with_meta(items, pagination::meta(limit, next)).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

impl CommentListQuery {
    async fn page(&self, state: &AppState) -> Result<(Option<(Timestamp, Uuid)>, i64), AppError> {
        let after = pagination::time_cursor(self.cursor.as_deref())?;
        let limit = pagination::page_size_of(state, self.page_size).await?;
        Ok((after, limit))
    }
}
