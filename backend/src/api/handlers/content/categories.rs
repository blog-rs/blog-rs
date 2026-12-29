use super::pagination;
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::json;
use crate::api::state::AppState;
use crate::error::AppError;
use crate::repo::catalog;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

pub(super) fn present_category(row: &catalog::CategoryRow) -> serde_json::Value {
    json!({
        "id": row.id,
        "slug": row.slug,
        "name": row.name,
        "description": row.description,
        "parent_id": row.parent_id,
        "article_count": row.article_count,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    })
}

/// Pagination for public category lists.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LimitQuery {
    page_size: Option<i64>,
    cursor: Option<String>,
}

/// `GET /api/v1/categories`
#[utoipa::path(
    get,
    path = "/api/v1/categories",
    tag = "categories",
    params(LimitQuery),
    responses((status = 200, description = "Categories", body = wire::Paged<wire::CategoryData>))
)]
pub async fn list_categories(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Response {
    let limit = match pagination::page_size_of(&state, query.page_size).await {
        Ok(size) => size,
        Err(error) => return error.into_response(),
    };
    let after = match query
        .cursor
        .as_deref()
        .map(pagination::category_cursor)
        .transpose()
    {
        Ok(after) => after,
        Err(error) => return error.into_response(),
    };
    match catalog::list_categories(state.db(), after, limit + 1).await {
        Ok(mut rows) => {
            let next = pagination::next_cursor(&mut rows, limit, |row| {
                format!("{}:{}", row.id.simple(), row.name)
            });
            let items: Vec<_> = rows.iter().map(present_category).collect();
            json::ok_with_meta(items, pagination::meta(limit, next)).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

/// `GET /api/v1/categories/{key}`
#[utoipa::path(
    get,
    path = "/api/v1/categories/{key}",
    tag = "categories",
    params(("key" = String, Path, description = "Slug or id")),
    responses((status = 200, description = "Category", body = wire::ApiResponse<wire::CategoryData>), (status=404,description="Not found",body=crate::error::ProblemDetails))
)]
pub async fn get_category(State(state): State<AppState>, Path(key): Path<String>) -> Response {
    let found = if let Ok(id) = Uuid::parse_str(&key) {
        match catalog::find_category(state.db(), id).await {
            Ok(None) => catalog::find_category_by_slug(state.db(), &key).await,
            result => result,
        }
    } else {
        catalog::find_category_by_slug(state.db(), &key).await
    };
    match found {
        Ok(Some(row)) => json::ok(present_category(&row)).into_response(),
        Ok(None) => AppError::NotFound.into_response(),
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}
