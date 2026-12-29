use super::{present_comment, resolve_article};
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{idempotency, json};
use crate::error::{AppError, FieldError};
use crate::repo;
use crate::repo::catalog;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

#[doc = concat!(
    "New comment or reply to a top-level comment. See [`",
    stringify!(create_comment),
    "`]."
)]
#[derive(Debug, Deserialize, Serialize, utoipa::ToSchema)]
pub struct CommentBody {
    content_md: String,
    parent_id: Option<Uuid>,
}

/// `POST /api/v1/articles/{key}/comments`
#[utoipa::path(
    post,
    path = "/api/v1/articles/{key}/comments",
    tag = "comments",
    params(
        ("key" = String, Path, description = "Article id or slug"),
        ("Idempotency-Key" = Option<String>, Header, description = "Key for replay of this request")
    ),
    request_body = CommentBody,
    responses((status = 201, description = "Created", body = wire::ApiResponse<wire::CommentData>), (status = 409, description = "Idempotency key conflict"))
)]
pub async fn create_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(key): Path<String>,
    Json(body): Json<CommentBody>,
) -> Response {
    match try_create_comment(&state, &headers, &user, &key, body).await {
        Ok(comment) => (StatusCode::CREATED, json::ok(comment)).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn try_create_comment(
    state: &AppState,
    headers: &HeaderMap,
    user: &CurrentUser,
    key: &str,
    body: CommentBody,
) -> Result<serde_json::Value, AppError> {
    user.require_csrf(state, headers).await?;
    if user.user.email_verified_at.is_none() {
        return Err(AppError::EmailVerificationRequired);
    }
    let request =
        idempotency::request(headers, format!("comment:{}", user.user.id), &(key, &body))?;
    let mut tx = state
        .db()
        .begin()
        .await
        .map_err(|error| AppError::Internal(error.into()))?;
    if let Some(response) = idempotency::replay(request.as_ref(), &mut tx).await? {
        return Ok(response);
    }
    let article = resolve_article(&mut *tx, key)
        .await?
        .filter(repo::articles::ArticleRow::is_publicly_visible)
        .ok_or(AppError::NotFound)?;
    if !article.allow_comment {
        return Err(AppError::forbidden("comments are closed on this article"));
    }
    let content = body.content_md.trim();
    if content.is_empty() || content.chars().count() > 10_000 {
        return Err(AppError::Validation(vec![FieldError {
            field: "content_md".to_owned(),
            message: "must contain between 1 and 10000 characters".to_owned(),
        }]));
    }
    let parent = reply_parent(&mut tx, article.id, body.parent_id).await?;
    // 评论他人文章 / 回复他人评论需要对应的 other.read。
    user.require_create_comment(article.author_id, parent.as_ref().map(|row| row.user_id))?;
    let depth = if parent.is_some() { 1 } else { 0 };
    let moderated = needs_moderation(&mut tx, &article, user).await?;
    let row = catalog::insert_comment(
        &mut tx,
        article.id,
        user.user.id,
        body.parent_id,
        depth,
        content,
        if moderated { "pending" } else { "visible" },
    )
    .await
    .map_err(|error| AppError::Internal(error.into()))?;
    let author = json!({
        "id": user.user.id,
        "username": user.user.username,
        "display_name": user.user.display_name,
    });
    repo::audit::append(
        &mut tx,
        user.audit("comment.created", "comment")
            .target(row.id.to_string()),
    )
    .await
    .map_err(|error| AppError::Internal(error.into()))?;
    let response = present_comment(row, Some(author));
    idempotency::finish(request.as_ref(), &mut tx, &response).await?;
    tx.commit()
        .await
        .map_err(|error| AppError::Internal(error.into()))?;
    Ok(response)
}

async fn reply_parent(
    conn: &mut sqlx::PgConnection,
    article_id: Uuid,
    parent_id: Option<Uuid>,
) -> Result<Option<catalog::CommentRow>, AppError> {
    let parent = if let Some(parent_id) = parent_id {
        let parent = catalog::find_comment(conn, parent_id)
            .await
            .map_err(|error| AppError::Internal(error.into()))?;
        match parent {
            Some(parent)
                if parent.article_id == article_id
                    && parent.depth == 0
                    && parent.status == "visible" =>
            {
                Some(parent)
            }
            _ => {
                return Err(AppError::Validation(vec![FieldError {
                    field: "parent_id".to_owned(),
                    message: "replies can only target a top-level comment on the same article"
                        .to_owned(),
                }]));
            }
        }
    } else {
        None
    };
    Ok(parent)
}

async fn needs_moderation(
    conn: &mut sqlx::PgConnection,
    article: &repo::articles::ArticleRow,
    user: &CurrentUser,
) -> Result<bool, AppError> {
    let moderated = match article.require_comment_approval.as_str() {
        _ if user.principal.is_admin => false,
        "on" => true,
        "off" => false,
        _ => catalog::moderation_enabled(conn)
            .await
            .map_err(|error| AppError::Internal(error.into()))?,
    };
    Ok(moderated)
}
