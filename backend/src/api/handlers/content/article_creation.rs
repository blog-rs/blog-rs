use super::{Peer, actor_of, article_data, slugify};
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{idempotency, json};
use crate::error::{AppError, FieldError};
use crate::perm::Resource;
use crate::repo::catalog;
use crate::service::articles::{ArticleService, NewArticleInput};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

#[doc = concat!(
    "Fields used to create an article. See [`",
    stringify!(create_article),
    "`]."
)]
#[derive(Debug, Deserialize, Serialize, utoipa::ToSchema)]
pub struct ArticleBody {
    title: String,
    slug: Option<String>,
    summary: Option<String>,
    content_md: String,
    category_id: Option<Uuid>,
    allow_comment: Option<bool>,
    require_comment_approval: Option<String>,
    locale: Option<String>,
}

/// `POST /api/v1/articles`
#[utoipa::path(
    post,
    path = "/api/v1/articles",
    tag = "articles",
    params(("Idempotency-Key" = Option<String>, Header, description = "Key for replay of this request")),
    request_body = ArticleBody,
    responses((status = 201, description = "Created", body = wire::ApiResponse<wire::ArticleDetail>), (status = 409, description = "Idempotency key or slug conflict"))
)]
pub async fn create_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    peer: Peer,
    Json(body): Json<ArticleBody>,
) -> Response {
    match try_create_article(&state, &headers, &user, peer, body).await {
        Ok(article) => (StatusCode::CREATED, json::ok(article)).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn try_create_article(
    state: &AppState,
    headers: &HeaderMap,
    user: &CurrentUser,
    peer: Peer,
    body: ArticleBody,
) -> Result<serde_json::Value, AppError> {
    user.require_csrf(state, headers).await?;
    user.require_create(Resource::Post)?;
    let request = idempotency::request(headers, format!("article:{}", user.user.id), &body)?;
    let mut tx = state
        .db()
        .begin()
        .await
        .map_err(|error| AppError::Internal(error.into()))?;
    if let Some(response) = idempotency::replay(request.as_ref(), &mut tx).await? {
        return Ok(response);
    }
    let slug = body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
        .map_or_else(|| slugify(&body.title), str::to_owned);
    if slug.is_empty() {
        return Err(AppError::Validation(vec![FieldError {
            field: "slug".to_owned(),
            message: "could not derive a slug from the title".to_owned(),
        }]));
    }
    let approval = article_data::approval_in(
        body.require_comment_approval
            .as_deref()
            .unwrap_or("inherit"),
    )?;
    let actor = actor_of(user, headers, state, peer);
    let row = ArticleService::create_in(
        &mut tx,
        &actor,
        NewArticleInput {
            slug,
            title: body.title,
            summary: body.summary.filter(|s| !s.is_empty()),
            content_md: body.content_md,
            locale: body.locale.unwrap_or_else(|| "zh-CN".to_owned()),
            category_id: body.category_id,
            allow_comment: body.allow_comment.unwrap_or(true),
            require_comment_approval: approval,
        },
    )
    .await
    .map_err(article_data::map_article)?;
    let category = if let Some(id) = row.category_id {
        catalog::category_refs(&mut *tx, &[id])
            .await
            .map_err(|error| AppError::Internal(error.into()))?
            .pop()
            .map(|(_, value)| value)
    } else {
        None
    };
    let author = json!({
        "id": user.user.id,
        "username": user.user.username,
        "display_name": user.user.display_name,
        "avatar_url": user.user.avatar_url,
    });
    let response = article_data::present_article(row, category.as_ref(), Some(author));
    idempotency::finish(request.as_ref(), &mut tx, &response).await?;
    tx.commit()
        .await
        .map_err(|error| AppError::Internal(error.into()))?;
    Ok(response)
}
