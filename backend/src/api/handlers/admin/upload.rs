use super::{media_dir, present_media};
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, image, json};
use crate::error::{AppError, FieldError};
use crate::perm::Resource;
use crate::repo;
use crate::repo::catalog;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// 从 `multipart/form-data` 里取出名为 `file` 的那一段。
///
/// 只支持浏览器 `FormData` 常见的写法，不实现完整 MIME。找不到字段就返回 422。
fn extract_file_part(body: &[u8], content_type: &str) -> Result<Vec<u8>, AppError> {
    let boundary = content_type
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("boundary="))
        .next()
        .map(|raw| raw.trim_matches('"').to_owned())
        .ok_or_else(|| {
            AppError::Validation(vec![FieldError {
                field: "file".to_owned(),
                message: "Content-Type must be multipart/form-data".to_owned(),
            }])
        })?;
    let marker = format!("--{boundary}");
    let text_lossy_search = |haystack: &[u8], needle: &[u8]| -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    };
    let marker_bytes = marker.as_bytes();
    let mut rest = body;
    while let Some(start) = text_lossy_search(rest, marker_bytes) {
        let after = &rest[start + marker_bytes.len()..];
        if after.starts_with(b"--") {
            break;
        }
        let after = after.strip_prefix(b"\r\n").unwrap_or(after);
        let Some(header_end) = text_lossy_search(after, b"\r\n\r\n") else {
            break;
        };
        let headers = &after[..header_end];
        let content = &after[header_end + 4..];
        let header_text = String::from_utf8_lossy(headers);
        let is_file = header_text.contains("name=\"file\"");
        let next = text_lossy_search(content, marker_bytes).unwrap_or(content.len());
        let mut file = content[..next].to_vec();
        if file.ends_with(b"\r\n") {
            file.truncate(file.len() - 2);
        }
        if is_file {
            return Ok(file);
        }
        rest = &content[next..];
    }
    Err(AppError::Validation(vec![FieldError {
        field: "file".to_owned(),
        message: "a multipart part named `file` is required".to_owned(),
    }]))
}

/// `POST /api/v1/media`
#[utoipa::path(
    post,
    path = "/api/v1/media",
    tag = "media",
    request_body(content = wire::UploadForm, content_type = "multipart/form-data"),
    responses((status = 201, description = "Uploaded", body = wire::ApiResponse<wire::MediaData>))
)]
pub async fn upload_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    request: Request,
) -> Response {
    // 鉴权必须在读请求体**之前**：把 `Bytes` 放在参数里会被提取器先整段读进内存，
    // 那样未授权的请求也能让服务端缓冲最多 `body_limit_bytes`（默认 3 MiB）的数据。
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    if let Err(error) = user.require_create(Resource::Post) {
        return error.into_response();
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let body = match Bytes::from_request(request, &state).await {
        Ok(body) => body,
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return AppError::PayloadTooLarge("upload exceeds the request limit".into())
                .into_response();
        }
        Err(error) => return error.into_response(),
    };
    let (bytes, info) = match validate_upload(&body, content_type) {
        Ok(image) => image,
        Err(error) => return error.into_response(),
    };
    store_media(&state, &user, bytes, info).await
}

async fn store_media(
    state: &AppState,
    user: &CurrentUser,
    bytes: Vec<u8>,
    info: image::ImageInfo,
) -> Response {
    let id = Uuid::now_v7();
    let object_key = id.simple().to_string();
    let hash = Sha256::digest(&bytes);
    let dir = media_dir();
    if let Err(error) = tokio::fs::create_dir_all(&dir).await {
        tracing::error!(error = %error, "failed to create media directory");
        return AppError::Internal(anyhow::anyhow!("media storage unavailable")).into_response();
    }
    let path = dir.join(&object_key);
    if let Err(error) = tokio::fs::write(&path, &bytes).await {
        let _ = tokio::fs::remove_file(&path).await;
        tracing::error!(error = %error, "failed to write media object");
        return AppError::Internal(anyhow::anyhow!("media storage unavailable")).into_response();
    }
    let size = i32::try_from(bytes.len()).unwrap_or(i32::MAX);
    let width = i32::try_from(info.width).unwrap_or(i32::MAX);
    let height = i32::try_from(info.height).unwrap_or(i32::MAX);
    let mut tx = match state.db().begin().await {
        Ok(tx) => tx,
        Err(error) => {
            let _ = tokio::fs::remove_file(&path).await;
            return handlers::internal(error).into_response();
        }
    };
    if let Err(error) = catalog::insert_media(
        &mut tx,
        id,
        user.user.id,
        &object_key,
        hash.as_slice(),
        info.mime,
        size,
        width,
        height,
    )
    .await
    {
        let _ = tokio::fs::remove_file(&path).await;
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    let entry = user.audit("media.upload", "media").target(id.to_string());
    if let Err(error) = repo::audit::append(&mut tx, entry).await {
        let _ = tokio::fs::remove_file(&path).await;
        return handlers::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        let _ = tokio::fs::remove_file(&path).await;
        return AppError::Internal(anyhow::anyhow!(error)).into_response();
    }
    match catalog::find_media(state.db(), id).await {
        Ok(Some(row)) => (StatusCode::CREATED, json::ok(present_media(&row))).into_response(),
        _ => AppError::Internal(anyhow::anyhow!("media row vanished")).into_response(),
    }
}

fn validate_upload(
    body: &[u8],
    content_type: &str,
) -> Result<(Vec<u8>, image::ImageInfo), AppError> {
    let bytes = extract_file_part(body, content_type)?;
    if bytes.len() > 2_097_152 {
        return Err(AppError::PayloadTooLarge(
            "images must be 2 MiB or smaller".to_owned(),
        ));
    }
    let Some(info) = image::sniff(&bytes) else {
        return Err(AppError::UnsupportedMediaType(
            "only png, jpeg, gif and webp images are accepted".to_owned(),
        ));
    };
    let pixels = u64::from(info.width) * u64::from(info.height);
    if pixels > 50_000_000 {
        return Err(AppError::PayloadTooLarge(
            "image dimensions are too large".to_owned(),
        ));
    }
    Ok((bytes, info))
}
