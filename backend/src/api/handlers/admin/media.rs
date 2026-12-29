use super::{LimitQuery, finish_page, media_dir};
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::AppError;
use crate::perm::Resource;
use crate::repo;
use crate::repo::catalog;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) fn present_media(row: &catalog::MediaRow) -> Value {
    json!({
        "id": row.id,
        "url": format!("/api/v1/media/{}", row.id),
        "mime": row.mime,
        "size_bytes": row.size_bytes,
        "width": row.width,
        "height": row.height,
        "uploaded_by": row.owner_id,
        "created_at": row.created_at,
    })
}

/// `GET /api/v1/media`
#[utoipa::path(
    get,
    path = "/api/v1/media",
    tag = "media",
    params(
        ("page_size" = Option<i64>, Query, description = "1–100, default and cap from site settings"),
        ("cursor" = Option<String>, Query, description = "Cursor from the previous page"),
        ("sort" = Option<String>, Query, description = "Supported order: created_at:desc")
    ),
    responses((status = 200, description = "Media", body = wire::Paged<wire::MediaData>))
)]
pub async fn list_media(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<LimitQuery>,
) -> Response {
    if let Err(error) = user.require_create(Resource::Post) {
        return error.into_response();
    }
    let (limit, after) = match query.page(&state).await {
        Ok(page) => page,
        Err(error) => return error.into_response(),
    };
    match catalog::list_media(state.db(), limit + 1, after).await {
        Ok(mut rows) => {
            let meta = finish_page(&mut rows, limit, |row| {
                format!("{}:{}", row.created_at.to_jiff().as_microsecond(), row.id)
            });
            let items: Vec<_> = rows.iter().map(present_media).collect();
            json::ok_with_meta(items, meta).into_response()
        }
        Err(error) => AppError::Internal(anyhow::anyhow!(error)).into_response(),
    }
}

/// `GET /api/v1/media/{id}`
#[utoipa::path(
    get,
    path = "/api/v1/media/{id}",
    tag = "media",
    params(("id" = Uuid, Path, description = "Media id")),
    responses((status = 200, description = "Image bytes", content(
        (wire::ImageBytes = "image/jpeg"),
        (wire::ImageBytes = "image/png"),
        (wire::ImageBytes = "image/webp"),
        (wire::ImageBytes = "image/gif"),
        (wire::ImageBytes = "image/avif")
    )))
)]
pub async fn get_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(error) = crate::api::middleware::check_media_hotlink(&headers, &state) {
        return error.into_response();
    }
    let row = match catalog::find_media(state.db(), id).await {
        Ok(Some(row)) => row,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(error) => return handlers::internal(error).into_response(),
    };
    let path = media_dir().join(&row.object_key);
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let mime = header::HeaderValue::from_str(&row.mime)
                .unwrap_or(header::HeaderValue::from_static("application/octet-stream"));
            (
                [
                    (header::CONTENT_TYPE, mime),
                    (
                        header::CACHE_CONTROL,
                        header::HeaderValue::from_static("public, max-age=86400"),
                    ),
                    (
                        header::CONTENT_SECURITY_POLICY,
                        header::HeaderValue::from_static("default-src 'none'; sandbox"),
                    ),
                ],
                Body::from(bytes),
            )
                .into_response()
        }
        Err(error) => {
            tracing::error!(error = %error, media_id = %id, "media file missing");
            AppError::NotFound.into_response()
        }
    }
}

/// `DELETE /api/v1/media/{id}`
#[utoipa::path(
    delete,
    path = "/api/v1/media/{id}",
    tag = "media",
    params(("id" = Uuid, Path, description = "Media id")),
    responses((status = 200, description = "Deleted", body = wire::ApiResponse<wire::Deleted>))
)]
pub async fn delete_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Response {
    try_delete_media(state, headers, user, id)
        .await
        .into_response()
}

async fn try_delete_media(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    id: Uuid,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    let row = catalog::find_media(state.db(), id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?;
    let own = row.owner_id == user.user.id;
    let any = user.principal.is_admin;
    if !own && !any {
        return Err(AppError::NotFound);
    }
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    catalog::delete_media(&mut tx, id)
        .await
        .map_err(handlers::internal)?;
    let entry = user.audit("media.delete", "media").target(id.to_string());
    repo::audit::append(&mut tx, entry)
        .await
        .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    if let Err(error) = tokio::fs::remove_file(media_dir().join(&row.object_key)).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!(%error, media_id = %id, "failed to remove deleted media file");
    }
    Ok(json::ok(json!({ "deleted": true })).into_response())
}
