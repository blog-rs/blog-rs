use super::{actor_of, article_data, articles, pagination};
use crate::api::dto::responses as wire;
use crate::api::handlers::Query;
use crate::api::json;
use crate::api::middleware::auth::MaybeUser;
use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::repo;
use crate::repo::articles::ArticleSort;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use jiff::Timestamp;
use serde::Deserialize;
use uuid::Uuid;

/// Article filters, sort order and continuation cursor.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ArticleListQuery {
    page_size: Option<i64>,
    cursor: Option<String>,
    sort: Option<String>,
    status: Option<String>,
    category_id: Option<Uuid>,
    author_id: Option<Uuid>,
    q: Option<String>,
}

/// `GET /api/v1/articles`
#[utoipa::path(
    get,
    path = "/api/v1/articles",
    tag = "articles",
    params(ArticleListQuery),
    responses((status = 200, description = "Page of article summaries without Markdown", body = wire::Paged<wire::ArticleSummary>))
)]
pub async fn list_articles(
    State(state): State<AppState>,
    headers: HeaderMap,
    MaybeUser(user): MaybeUser,
    Query(query): Query<ArticleListQuery>,
) -> Response {
    let raw_sort = query.sort.as_deref().unwrap_or("published_at:desc");
    let Some(sort) = ArticleSort::parse(raw_sort) else {
        return AppError::Validation(vec![FieldError {
            field: "sort".to_owned(),
            message: "unsupported sort".to_owned(),
        }])
        .into_response();
    };
    let cursor = match pagination::cursor_of(query.cursor.as_deref()).and_then(|cursor| {
        if sort != ArticleSort::ViewCountDesc
            && cursor.is_some_and(|c| Timestamp::from_microsecond(c.key).is_err())
        {
            Err(pagination::invalid_cursor())
        } else {
            Ok(cursor)
        }
    }) {
        Ok(cursor) => cursor,
        Err(error) => return error.into_response(),
    };
    let actor = user
        .as_ref()
        .map(|user| actor_of(user, &headers, &state, None));
    let page_size = match pagination::page_size_of(&state, query.page_size).await {
        Ok(size) => size,
        Err(error) => return error.into_response(),
    };
    let filter = repo::articles::ListFilter {
        status: query.status,
        author_id: query.author_id,
        category_id: query.category_id,
        query: query.q.filter(|q| !q.is_empty()),
        ..repo::articles::ListFilter::default()
    };
    match articles(&state)
        .list(actor.as_ref(), filter, sort, cursor, page_size)
        .await
    {
        Ok(page) => match article_data::present_articles(&state, page.items).await {
            Ok(items) => json::ok_with_meta(items, pagination::meta(page_size, page.next_cursor))
                .into_response(),
            Err(error) => error.into_response(),
        },
        Err(error) => article_data::map_article(error).into_response(),
    }
}
