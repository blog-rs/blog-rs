use super::{Peer, actor_of, article_data, articles};
use crate::api::dto::responses as wire;
use crate::api::json;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::service::articles::EditArticleInput;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

// Omission preserves the old value. Explicit null clears nullable fields.
fn nullable_patch<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(input).map(Some)
}

#[doc = concat!(
    "Changes to an article. Omitted fields keep their current values. See [`",
    stringify!(update_article),
    "`]."
)]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ArticlePatch {
    title: Option<String>,
    slug: Option<String>,
    #[serde(default, deserialize_with = "nullable_patch")]
    summary: Option<Option<String>>,
    content_md: Option<String>,
    #[serde(default, deserialize_with = "nullable_patch")]
    category_id: Option<Option<Uuid>>,
    allow_comment: Option<bool>,
    require_comment_approval: Option<String>,
    locale: Option<String>,
}

/// `PATCH /api/v1/articles/{key}`
#[utoipa::path(
    patch,
    path = "/api/v1/articles/{key}",
    tag = "articles",
    params(("key" = String, Path, description = "Slug")),
    request_body = ArticlePatch,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::ArticleDetail>))
)]
pub async fn update_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    peer: Peer,
    Path(key): Path<String>,
    Json(body): Json<ArticlePatch>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let approval = match body
        .require_comment_approval
        .as_deref()
        .map(article_data::approval_in)
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let actor = actor_of(&user, &headers, &state, peer);
    match articles(&state)
        .update(
            &actor,
            &key,
            EditArticleInput {
                slug: body.slug,
                title: body.title,
                summary: body.summary.map(|v| v.filter(|s| !s.is_empty())),
                content_md: body.content_md,
                locale: body.locale,
                category_id: body.category_id,
                allow_comment: body.allow_comment,
                require_comment_approval: approval,
            },
        )
        .await
    {
        Ok(row) => match article_data::present_articles(&state, vec![row]).await {
            Ok(mut items) => json::ok(items.pop()).into_response(),
            Err(error) => error.into_response(),
        },
        Err(error) => article_data::map_article(error).into_response(),
    }
}

/// `DELETE /api/v1/articles/{key}`
#[utoipa::path(
    delete,
    path = "/api/v1/articles/{key}",
    tag = "articles",
    params(("key" = String, Path, description = "Slug")),
    responses((status = 200, description = "Deleted", body = wire::ApiResponse<wire::Deleted>))
)]
pub async fn delete_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    peer: Peer,
    Path(key): Path<String>,
) -> Response {
    if let Err(error) = user.require_csrf(&state, &headers).await {
        return error.into_response();
    }
    let actor = actor_of(&user, &headers, &state, peer);
    match articles(&state).delete(&actor, &key).await {
        Ok(()) => json::ok(json!({ "deleted": true })).into_response(),
        Err(error) => article_data::map_article(error).into_response(),
    }
}
