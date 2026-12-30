use super::pagination;
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::json;
use crate::api::middleware::auth::MaybeUser;
use crate::api::state::AppState;
use crate::error::AppError;
use crate::repo::articles::Cursor;
use crate::repo::catalog;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

pub(super) fn present_page(
    row: &catalog::PageRow,
    author: Option<&catalog::AuthorRef>,
) -> serde_json::Value {
    json!({
        "id": row.id,
        "slug": row.slug,
        "title": row.title,
        "content_md": row.content_md,
        "status": row.status,
        "published_at": row.published_at,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
        "author": author.map(|a| json!({
            "id": a.id,
            "username": a.username,
            "display_name": a.display_name,
        })),
    })
}

/// Pagination and filters for standalone pages.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageListQuery {
    page_size: Option<i64>,
    cursor: Option<String>,
    status: Option<String>,
}

/// `GET /api/v1/pages`
#[utoipa::path(
    get,
    path = "/api/v1/pages",
    tag = "pages",
    params(PageListQuery),
    responses((status = 200, description = "Pages", body = wire::Paged<wire::PageData>))
)]
pub async fn list_pages(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Query(query): Query<PageListQuery>,
) -> Response {
    let include_drafts = user.as_ref().is_some_and(|user| user.principal.is_admin);
    let limit = match pagination::page_size_of(&state, query.page_size).await {
        Ok(size) => size,
        Err(error) => return error.into_response(),
    };
    let after = match query
        .cursor
        .as_deref()
        .map(pagination::page_cursor)
        .transpose()
    {
        Ok(after) => after,
        Err(error) => return error.into_response(),
    };
    match catalog::list_pages(
        state.db(),
        include_drafts,
        query.status.as_deref(),
        after,
        limit + 1,
    )
    .await
    {
        Ok(mut rows) => {
            let next = pagination::next_cursor(&mut rows, limit, |row| {
                let kind = if row.published_at.is_some() { 'p' } else { 'd' };
                let cursor =
                    Cursor::from_timestamp(row.published_at.unwrap_or(row.created_at), row.id);
                format!("{kind}{}", cursor.encode())
            });
            let ids: Vec<Uuid> = rows.iter().map(|r| r.author_id).collect();
            let authors = catalog::authors_by_ids(state.db(), &ids).await.ok();
            let map: HashMap<Uuid, catalog::AuthorRef> = authors
                .unwrap_or_default()
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            let items: Vec<_> = rows
                .iter()
                .map(|row| present_page(row, map.get(&row.author_id)))
                .collect();
            json::ok_with_meta(items, pagination::meta(limit, next)).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

/// `GET /api/v1/pages/{slug}`
#[utoipa::path(
    get,
    path = "/api/v1/pages/{slug}",
    tag = "pages",
    params(("slug" = String, Path, description = "Page slug")),
    responses((status = 200, description = "Page", body = wire::ApiResponse<wire::PageData>), (status=301,description="Published page moved"),(status=404,description="Not found",body=crate::error::ProblemDetails))
)]
pub async fn get_page(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(slug): Path<String>,
) -> Response {
    let row = match catalog::find_page(state.db(), &slug).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            return match catalog::page_slug_redirect(state.db(), &slug).await {
                Ok(Some(current)) => (
                    StatusCode::MOVED_PERMANENTLY,
                    [(header::LOCATION, format!("/api/v1/pages/{current}"))],
                )
                    .into_response(),
                Ok(None) => AppError::NotFound.into_response(),
                Err(error) => AppError::Internal(error.into()).into_response(),
            };
        }
        Err(error) => return AppError::Internal(anyhow::anyhow!(error)).into_response(),
    };
    // 页面属于站点级内容，只有内置管理员能看草稿。
    let can_see_draft = user.as_ref().is_some_and(|user| user.principal.is_admin);
    if row.status != "published" && !can_see_draft {
        return AppError::NotFound.into_response();
    }
    let authors = catalog::authors_by_ids(state.db(), &[row.author_id])
        .await
        .unwrap_or_default();
    json::ok(present_page(&row, authors.first())).into_response()
}
