use super::require_verified;
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::handlers::content::{meta, next_cursor, page_size_of, time_cursor};
use crate::api::json;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::error::AppError;
use crate::repo::articles::Cursor;
use crate::repo::social;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

/// `PUT /api/v1/articles/{id}/like`
#[utoipa::path(
    put,
    path = "/api/v1/articles/{id}/like",
    tag = "articles",
    params(("id" = Uuid, Path, description = "Article id")),
    responses((status = 200, description = "Liked", body = wire::ApiResponse<wire::LikeResult>), (status = 404, description = "Article not found", body = crate::error::ProblemDetails))
)]
pub async fn like_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = require_verified(&user) {
        return error.into_response();
    }
    match social::put_like(state.db(), user.user.id, id).await {
        Ok(Some(count)) => {
            json::ok(json!({ "article_id": id, "liked": true, "like_count": count }))
                .into_response()
        }
        Ok(None) => AppError::NotFound.into_response(),
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

/// `DELETE /api/v1/articles/{id}/like`
#[utoipa::path(
    delete,
    path = "/api/v1/articles/{id}/like",
    tag = "articles",
    params(("id" = Uuid, Path, description = "Article id")),
    responses((status = 200, description = "Removed", body = wire::ApiResponse<wire::LikeResult>))
)]
pub async fn unlike_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = social::delete_like(state.db(), user.user.id, id).await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    let count = social::count_likes(state.db(), id).await.unwrap_or(0);
    json::ok(json!({ "article_id": id, "liked": false, "like_count": count })).into_response()
}

/// `PUT /api/v1/articles/{id}/bookmark`
#[utoipa::path(
    put,
    path = "/api/v1/articles/{id}/bookmark",
    tag = "articles",
    params(("id" = Uuid, Path, description = "Article id")),
    responses((status = 200, description = "Bookmarked", body = wire::ApiResponse<wire::BookmarkResult>), (status = 404, description = "Article not found", body = crate::error::ProblemDetails))
)]
pub async fn bookmark_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = require_verified(&user) {
        return error.into_response();
    }
    match social::put_bookmark(state.db(), user.user.id, id).await {
        Ok(Some(())) => json::ok(json!({ "article_id": id, "bookmarked": true })).into_response(),
        Ok(None) => AppError::NotFound.into_response(),
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

/// `DELETE /api/v1/articles/{id}/bookmark`
#[utoipa::path(
    delete,
    path = "/api/v1/articles/{id}/bookmark",
    tag = "articles",
    params(("id" = Uuid, Path, description = "Article id")),
    responses((status = 200, description = "Removed", body = wire::ApiResponse<wire::BookmarkResult>))
)]
pub async fn unbookmark_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = social::delete_bookmark(state.db(), user.user.id, id).await {
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    json::ok(json!({ "article_id": id, "bookmarked": false })).into_response()
}

/// Pagination for the signed-in user’s bookmarks.
#[derive(Debug, Deserialize)]
pub struct LimitQuery {
    /// Maximum number of bookmarks to return.
    pub page_size: Option<i64>,
    /// Opaque cursor from the previous response.
    pub cursor: Option<String>,
}

/// `GET /api/v1/users/me/bookmarks`
#[utoipa::path(
    get,
    path = "/api/v1/users/me/bookmarks",
    tag = "users",
    params(
        ("cursor" = Option<String>, Query, description = "Opaque continuation cursor"),
        ("page_size" = Option<i64>, Query, description = "1–100, default and cap from site settings")
    ),
    responses(
        (status = 200, description = "Bookmarked article IDs", body = wire::BookmarkIds),
        (status = 422, description = "Invalid cursor or page size", body = crate::error::ProblemDetails)
    )
)]
pub async fn my_bookmarks(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<LimitQuery>,
) -> Response {
    let limit = match page_size_of(&state, query.page_size).await {
        Ok(size) => size,
        Err(error) => return error.into_response(),
    };
    let after = match time_cursor(query.cursor.as_deref()) {
        Ok(after) => after,
        Err(error) => return error.into_response(),
    };
    match social::list_bookmarks(state.db(), user.user.id, after, limit + 1).await {
        Ok(mut rows) => {
            let next = next_cursor(&mut rows, limit, |row| {
                Cursor {
                    key: row.created_at.to_jiff().as_microsecond(),
                    id: row.id,
                }
                .encode()
            });
            let ids: Vec<_> = rows.into_iter().map(|row| row.article_id).collect();
            json::ok_with_meta(ids, meta(limit, next)).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}
