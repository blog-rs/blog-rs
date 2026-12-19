use super::{Peer, actor_of, article_data, articles};
use crate::api::handlers::setup::client_ip;
use crate::api::middleware::auth::MaybeUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::AppError;
use crate::kv::KvStore;
use crate::perm::{Action, Resource};
use crate::repo;
use crate::service::articles::{Actor, ArticleService};
use axum::Extension;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use uuid::Uuid;

/// `GET /api/v1/articles/{key}`
#[utoipa::path(
    get,
    path = "/api/v1/articles/{key}",
    tag = "articles",
    params(("key" = String, Path, description = "Slug or id")),
    responses(
        (status = 200, description = "Article"),
        (status = 301, description = "Slug moved"),
        (status = 404, description = "Not found")
    )
)]
pub async fn get_article(
    State(state): State<AppState>,
    headers: HeaderMap,
    MaybeUser(user): MaybeUser,
    Path(key): Path<String>,
) -> Response {
    let actor = user
        .as_ref()
        .map(|user| actor_of(user, &headers, &state, None));
    let svc = articles(&state);
    let slug = match article_slug(&state, &key).await {
        Ok(slug) => slug,
        Err(error) => return error.into_response(),
    };
    match svc.get_visible(actor.as_ref(), &slug).await {
        Ok(Some(row)) => {
            let can_edit = user.as_ref().is_some_and(|user| {
                user.principal
                    .can(Resource::Post, Action::Update, row.author_id)
                    .is_allow()
            });
            match article_data::present_articles(&state, vec![row]).await {
                Ok(mut items) => {
                    let article = items.pop().map(|mut article| {
                        article["can_edit"] = json!(can_edit);
                        article
                    });
                    (
                        [(header::CACHE_CONTROL, "private, no-store")],
                        json::ok(article),
                    )
                        .into_response()
                }
                Err(error) => error.into_response(),
            }
        }
        Ok(None) => redirect_old_slug(&svc, actor.as_ref(), &key).await,
        Err(error) => article_data::map_article(error).into_response(),
    }
}

/// `POST /api/v1/articles/{key}/view`
/// `POST /api/v1/articles/{key}/views`
#[utoipa::path(
    post,
    path = "/api/v1/articles/{key}/views",
    tag = "articles",
    params(("key" = String, Path, description = "Article slug or id")),
    responses((status = 200, description = "Recorded view"), (status = 404, description = "No public article"))
)]
pub async fn record_article_view(
    State(state): State<AppState>,
    Path(key): Path<String>,
    headers: HeaderMap,
    peer: Peer,
    MaybeUser(user): MaybeUser,
) -> Response {
    let (id, count) = match repo::articles::public_counter(state.db(), &key).await {
        Ok(Some(counter)) => counter,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(error) => return AppError::Internal(error.into()).into_response(),
    };
    let viewer = if let Some(user) = user {
        user.user.id.to_string()
    } else {
        let ip = client_ip(
            &headers,
            &state,
            peer.map(|Extension(ConnectInfo(addr))| addr),
        );
        let agent = headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        repo::factors::sha256_hex(&format!("{}:{agent}", ip.unwrap_or_default()))
    };
    let visits = state
        .kv()
        .incr_by(
            &format!("views:{id}:{viewer}"),
            1,
            std::time::Duration::from_secs(60),
        )
        .await;
    if matches!(visits, Ok(n) if n > 1) {
        return (
            [(header::CACHE_CONTROL, "no-store")],
            json::ok(json!({ "view_count": count })),
        )
            .into_response();
    }
    match repo::articles::record_view(state.db(), &id.to_string()).await {
        Ok(Some(view_count)) => (
            [(header::CACHE_CONTROL, "no-store")],
            json::ok(json!({ "view_count": view_count })),
        )
            .into_response(),
        Ok(None) => AppError::NotFound.into_response(),
        Err(error) => AppError::Internal(error.into()).into_response(),
    }
}

async fn article_slug(state: &AppState, key: &str) -> Result<String, AppError> {
    let Ok(id) = Uuid::parse_str(key) else {
        return Ok(key.to_owned());
    };
    let slug = repo::articles::find_by_id(state.db(), id)
        .await
        .map_err(handlers::internal)?
        .ok_or(AppError::NotFound)?
        .slug;
    Ok(slug)
}

async fn redirect_old_slug(svc: &ArticleService, actor: Option<&Actor>, key: &str) -> Response {
    match svc.resolve_old_slug(actor, key).await {
        Ok(Some(current)) => (
            StatusCode::MOVED_PERMANENTLY,
            [
                (header::LOCATION, format!("/api/v1/articles/{current}")),
                (header::CACHE_CONTROL, "private, no-store".to_owned()),
            ],
        )
            .into_response(),
        Ok(None) => AppError::NotFound.into_response(),
        Err(error) => article_data::map_article(error).into_response(),
    }
}
