use super::{content_error, present_category, slugify};
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::AppError;
use crate::repo;
use crate::repo::catalog;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

/// Category details and optional parent category.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CategoryBody {
    name: String,
    slug: Option<String>,
    description: Option<String>,
    parent_id: Option<Uuid>,
}

/// `POST /api/v1/categories`
#[utoipa::path(
    post,
    path = "/api/v1/categories",
    tag = "categories",
    request_body = CategoryBody,
    responses((status = 201, description = "Created", body = wire::ApiResponse<wire::CategoryData>))
)]
pub async fn create_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<CategoryBody>,
) -> Response {
    try_create_category(state, headers, user, body)
        .await
        .into_response()
}

async fn try_create_category(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    body: CategoryBody,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    user.require_admin()?;
    let slug = body
        .slug
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| slugify(&body.name));
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    let id = catalog::insert_category(
        &mut tx,
        &slug,
        &body.name,
        body.description.as_deref().unwrap_or(""),
        user.user.id,
        body.parent_id,
    )
    .await
    .map_err(content_error)?;
    repo::audit::append(
        &mut tx,
        user.audit("category.created", "category")
            .target(id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(match catalog::find_category(state.db(), id).await {
        Ok(Some(row)) => (StatusCode::CREATED, json::ok(present_category(&row))).into_response(),
        _ => AppError::Internal(anyhow::anyhow!("category vanished")).into_response(),
    })
}

/// `PATCH /api/v1/categories/{id}`
#[utoipa::path(
    patch,
    path = "/api/v1/categories/{key}",
    tag = "categories",
    params(("key" = Uuid, Path, description = "Category id")),
    request_body = CategoryBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::CategoryData>))
)]
pub async fn update_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<CategoryBody>,
) -> Response {
    try_update_category(state, headers, user, id, body)
        .await
        .into_response()
}

async fn try_update_category(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    id: Uuid,
    body: CategoryBody,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    let existing = catalog::find_category(state.db(), id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    user.require_admin()?;
    let slug = body
        .slug
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(existing.slug);
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    catalog::update_category(
        &mut tx,
        id,
        &slug,
        &body.name,
        body.description.as_deref().unwrap_or(&existing.description),
        body.parent_id.or(existing.parent_id),
    )
    .await
    .map_err(content_error)?;
    repo::audit::append(
        &mut tx,
        user.audit("category.updated", "category")
            .target(id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(match catalog::find_category(state.db(), id).await {
        Ok(Some(row)) => json::ok(present_category(&row)).into_response(),
        _ => AppError::NotFound.into_response(),
    })
}

/// `DELETE /api/v1/categories/{id}`
#[utoipa::path(
    delete,
    path = "/api/v1/categories/{key}",
    tag = "categories",
    params(("key" = Uuid, Path, description = "Category id")),
    responses((status = 200, description = "Deleted", body = wire::ApiResponse<wire::Deleted>))
)]
pub async fn delete_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    try_delete_category(state, headers, user, id)
        .await
        .into_response()
}

async fn try_delete_category(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    id: Uuid,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    let _existing = catalog::find_category(state.db(), id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    user.require_admin()?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    catalog::delete_category(&mut tx, id)
        .await
        .map_err(handlers::internal)?;
    repo::audit::append(
        &mut tx,
        user.audit("category.deleted", "category")
            .target(id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(json::ok(json!({ "deleted": true })).into_response())
}
