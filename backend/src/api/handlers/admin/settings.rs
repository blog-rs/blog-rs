use super::authorization;
use crate::api::dto::responses as wire;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::api::{handlers, json};
use crate::error::{AppError, FieldError};
use crate::repo;
use crate::repo::catalog;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};

const PUBLIC_KEYS: &[&str] = &[
    "site.title",
    "site.description",
    "site.base_url",
    "site.default_timezone",
    "registration.enabled",
    "registration.default_group",
    "registration.require_email_verification",
    "comment.moderation_enabled",
    "content.default_page_size",
    "content.max_page_size",
    "content.post_requires_approval",
    "csp.extra_directives",
];

/// `GET /api/v1/settings`
#[utoipa::path(
    get,
    path = "/api/v1/settings",
    tag = "settings",
    responses((status = 200, description = "Settings", body = wire::ApiResponse<wire::SettingsData>))
)]
pub async fn get_settings(
    State(state): State<AppState>,
    user: crate::api::middleware::auth::MaybeUser,
) -> Response {
    let show_all = user.0.as_ref().is_some_and(|user| user.principal.is_admin);
    let rows = match catalog::list_settings(state.db()).await {
        Ok(rows) => rows,
        Err(error) => return AppError::Internal(anyhow::anyhow!(error)).into_response(),
    };
    let mut map = Map::new();
    for row in rows {
        if show_all || PUBLIC_KEYS.contains(&row.key.as_str()) {
            map.insert(row.key, row.value);
        }
    }
    if let Some(origin) = state.config().auth.site_origin() {
        map.insert("site.base_url".into(), Value::String(origin.to_owned()));
        if show_all {
            map.insert("security.site_url_managed".into(), Value::Bool(true));
        }
    }
    json::ok(Value::Object(map)).into_response()
}

/// `PATCH /api/v1/settings`
#[utoipa::path(
    patch,
    path = "/api/v1/settings",
    tag = "settings",
    request_body = Object,
    responses((status = 200, description = "Updated", body = wire::ApiResponse<wire::SettingsData>))
)]
pub async fn patch_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<Map<String, Value>>,
) -> Response {
    try_patch_settings(state, headers, user, body)
        .await
        .into_response()
}

async fn try_patch_settings(
    state: AppState,
    headers: HeaderMap,
    user: CurrentUser,
    body: Map<String, Value>,
) -> Result<Response, AppError> {
    user.require_csrf(&state, &headers).await?;
    user.require_admin()?;
    let mut tx = state.db().begin().await.map_err(handlers::internal)?;
    let current = catalog::settings_for_update(&mut tx)
        .await
        .map_err(handlers::internal)?;
    if state.config().auth.site_origin().is_some() && body.contains_key("site.base_url") {
        return Err(AppError::Validation(vec![FieldError {
            field: "site.base_url".into(),
            message: "managed by BLOG_PUBLIC_BASE_URL".into(),
        }]));
    }
    validate_pagination(&body, &current)?;
    let errors: Vec<_> = body
        .iter()
        .filter_map(|(key, value)| {
            let message = setting_error(key, value, &current)?;
            Some(FieldError {
                field: key.clone(),
                message: message.to_owned(),
            })
        })
        .collect();
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    for (key, value) in &body {
        catalog::update_setting(&mut tx, key, value, user.user.id)
            .await
            .map_err(handlers::internal)?;
    }
    repo::audit::append(&mut tx, user.audit("setting.update", "setting"))
        .await
        .map_err(handlers::internal)?;
    tx.commit().await.map_err(handlers::internal)?;
    Ok(get_settings(
        State(state),
        crate::api::middleware::auth::MaybeUser(Some(user)),
    )
    .await)
}

/// `site.base_url` 必须是绝对 http(s) URL：canonical / sitemap / RSS 都以它为前缀。
fn is_absolute_http_url(value: &str) -> bool {
    crate::config::valid_origin(value)
}

fn setting_error(
    key: &str,
    value: &Value,
    current: &[catalog::SettingRow],
) -> Option<&'static str> {
    if key == "eol.safe_mode_strict" || key.starts_with("security.") {
        return Some("is read-only");
    }
    let Some(existing) = current
        .iter()
        .find(|row| row.key == key)
        .filter(|_| PUBLIC_KEYS.contains(&key))
    else {
        return Some("is not a known setting key");
    };
    if std::mem::discriminant(&existing.value) != std::mem::discriminant(value) {
        return Some("value type does not match the stored setting");
    }
    match key {
        "site.default_timezone" if !value.as_str().is_some_and(crate::api::timezone::validate) => {
            Some("must be a valid IANA time zone")
        }
        "site.base_url" if !value.as_str().is_some_and(is_absolute_http_url) => {
            Some("must be an absolute http(s) URL")
        }
        _ => None,
    }
}

fn validate_pagination(
    body: &Map<String, Value>,
    current: &[catalog::SettingRow],
) -> Result<(), AppError> {
    let default_key = "content.default_page_size";
    let max_key = "content.max_page_size";
    if body.contains_key(default_key) || body.contains_key(max_key) {
        let number = |key: &str| {
            body.get(key)
                .or_else(|| {
                    current
                        .iter()
                        .find(|row| row.key == key)
                        .map(|row| &row.value)
                })
                .and_then(Value::as_u64)
                .filter(|n| (1..=100).contains(n))
        };
        if !matches!((number(default_key), number(max_key)), (Some(default), Some(max)) if default <= max)
        {
            return Err(authorization::field_error(
                if body.contains_key(default_key) {
                    default_key
                } else {
                    max_key
                },
                "expected integers with 1 <= default_page_size <= max_page_size <= 100",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn single_pagination_update_checks_the_stored_other_bound() {
        let current = [
            catalog::SettingRow {
                key: "content.default_page_size".into(),
                value: json!(20),
            },
            catalog::SettingRow {
                key: "content.max_page_size".into(),
                value: json!(50),
            },
        ];
        let mut body = Map::new();
        body.insert("content.max_page_size".into(), json!(19));
        assert!(validate_pagination(&body, &current).is_err());
        body.insert("content.max_page_size".into(), json!(20));
        assert!(validate_pagination(&body, &current).is_ok());
        body.insert("content.default_page_size".into(), json!(21));
        assert!(validate_pagination(&body, &current).is_err());
    }

    #[test]
    fn settings_distinguish_read_only_unknown_and_wrong_types() {
        let current = [catalog::SettingRow {
            key: "site.title".into(),
            value: json!("Blog"),
        }];
        assert_eq!(
            setting_error("security.example", &json!(true), &current),
            Some("is read-only")
        );
        assert_eq!(
            setting_error("site.unknown", &json!(true), &current),
            Some("is not a known setting key")
        );
        assert_eq!(
            setting_error("site.title", &json!(true), &current),
            Some("value type does not match the stored setting")
        );
        assert_eq!(
            setting_error("site.title", &json!("Updated"), &current),
            None
        );
    }

    #[test]
    fn site_base_url_requires_an_absolute_http_url() {
        assert!(is_absolute_http_url("https://blog.example.com"));
        assert!(is_absolute_http_url("http://127.0.0.1:8080/"));
        assert!(!is_absolute_http_url("blog.example.com"));
        assert!(!is_absolute_http_url("/relative"));
        assert!(!is_absolute_http_url("ftp://example.com"));
        assert!(!is_absolute_http_url("https://"));
        assert!(!is_absolute_http_url(" https://example.com"));
    }
}
