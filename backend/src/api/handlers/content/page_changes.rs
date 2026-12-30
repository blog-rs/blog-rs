use super::{content_error, present_page, slugify};
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::{AppError, FieldError};
use crate::repo;
use crate::repo::catalog;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

/// Page content and optional publishing settings.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PageBody {
    title: String,
    slug: Option<String>,
    content_md: String,
    status: Option<String>,
}

fn invalid_page_status() -> AppError {
    AppError::Validation(vec![FieldError {
        field: "status".into(),
        message: "expected draft or published".into(),
    }])
}

/// `POST /api/v1/pages`
#[utoipa::path(
    post,
    path = "/api/v1/pages",
    tag = "pages",
    request_body = PageBody,
    responses((status = 201, description = "Created", body = wire::ApiResponse<wire::PageData>))
)]
pub async fn create_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<PageBody>,
) -> Response {
    try_create_page(state, headers, user, body)
        .await
        .into_response()
}

async fn try_create_page(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    body: PageBody,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    user.require_admin()?;
    if !matches!(body.status.as_deref(), None | Some("draft" | "published")) {
        return Err(invalid_page_status());
    }
    let slug = body
        .slug
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| slugify(&body.title));
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    let id = catalog::insert_page(&mut tx, &slug, &body.title, &body.content_md, user.user.id)
        .await
        .map_err(content_error)?;
    if body.status.as_deref() == Some("published") {
        user.require_admin()?;
        catalog::update_page(
            &mut tx,
            id,
            &slug,
            &body.title,
            &body.content_md,
            Some(true),
        )
        .await
        .map_err(handlers::internal)?;
    }
    repo::audit::append(
        &mut tx,
        user.audit("page.created", "page").target(id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(match catalog::find_page(state.db(), &slug).await {
        Ok(Some(row)) => (StatusCode::CREATED, json::ok(present_page(&row, None))).into_response(),
        _ => AppError::Internal(anyhow::anyhow!("page vanished after insert")).into_response(),
    })
}

/// `PATCH /api/v1/pages/{slug}`
#[utoipa::path(
    patch,
    path = "/api/v1/pages/{slug}",
    tag = "pages",
    params(("slug" = String, Path, description = "Current slug")),
    request_body = PageBody,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::PageData>))
)]
pub async fn update_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(slug): Path<String>,
    Json(body): Json<PageBody>,
) -> Response {
    try_update_page(state, headers, user, slug, body)
        .await
        .into_response()
}

async fn try_update_page(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    slug: String,
    body: PageBody,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    let existing = catalog::find_page(state.db(), &slug)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    user.require_admin()?;
    let new_slug = body
        .slug
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| existing.slug.clone());
    let publish = match body.status.as_deref() {
        Some("published") => Some(true),
        Some("draft") => Some(false),
        None => None,
        Some(_) => return Err(invalid_page_status()),
    };
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    if new_slug != existing.slug {
        catalog::remember_slug(&mut tx, "page", &existing.slug, existing.id)
            .await
            .map_err(handlers::internal)?;
    }
    catalog::update_page(
        &mut tx,
        existing.id,
        &new_slug,
        &body.title,
        &body.content_md,
        publish,
    )
    .await
    .map_err(content_error)?;
    repo::audit::append(
        &mut tx,
        user.audit("page.updated", "page")
            .target(existing.id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(match catalog::find_page(state.db(), &new_slug).await {
        Ok(Some(row)) => json::ok(present_page(&row, None)).into_response(),
        _ => AppError::NotFound.into_response(),
    })
}

/// `DELETE /api/v1/pages/{slug}`
#[utoipa::path(
    delete,
    path = "/api/v1/pages/{slug}",
    tag = "pages",
    params(("slug" = String, Path, description = "Page slug")),
    responses((status = 200, description = "Deleted", body = wire::ApiResponse<wire::Deleted>))
)]
pub async fn delete_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(slug): Path<String>,
) -> Response {
    try_delete_page(state, headers, user, slug)
        .await
        .into_response()
}

async fn try_delete_page(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    slug: String,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    user.require_admin()?;
    let existing = catalog::find_page(state.db(), &slug)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    catalog::delete_page(&mut tx, existing.id)
        .await
        .map_err(handlers::internal)?;
    repo::audit::append(
        &mut tx,
        user.audit("page.deleted", "page")
            .target(existing.id.to_string()),
    )
    .await
    .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(json::ok(json!({ "deleted": true })).into_response())
}
