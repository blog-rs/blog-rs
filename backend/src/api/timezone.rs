//! Request timezone negotiation and rendering of documented response timestamps.

use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use jiff::{Timestamp, fmt::temporal::DateTimePrinter, tz::TimeZone};
use serde_json::Value;

use crate::api::state::AppState;
use crate::api::{cookies, json};
use crate::error::{AppError, FieldError};
use crate::repo::catalog;

const TIMESTAMPS: &[&str] = &[
    "acknowledged_at",
    "completed_at",
    "created_at",
    "email_verified_at",
    "expires_at",
    "last_login_at",
    "publish_at",
    "published_at",
    "updated_at",
];

tokio::task_local! {
    static USER_ZONE: RefCell<Option<String>>;
}

#[derive(Clone)]
pub(crate) struct Payload(pub Value);

pub(crate) fn capture() -> bool {
    USER_ZONE.try_with(|_| ()).is_ok()
}

pub(crate) fn record_user_zone(zone: &str) {
    let _ = USER_ZONE.try_with(|slot| slot.replace(Some(zone.to_owned())));
}

fn named_zone(name: &str) -> Option<TimeZone> {
    // Require an exact IANA identifier, including case, for both headers and profiles.
    TimeZone::get(name)
        .ok()
        .filter(|zone| zone.iana_name() == Some(name))
}

pub(crate) fn validate(name: &str) -> bool {
    named_zone(name).is_some()
}

fn requested_zone(headers: &HeaderMap) -> Result<Option<TimeZone>, AppError> {
    let values = headers.get_all("x-timezone");
    let mut values = values.iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_none()
        && let Ok(value) = value.to_str()
        && let Some(zone) = named_zone(value)
    {
        return Ok(Some(zone));
    }
    Err(AppError::Validation(vec![FieldError {
        field: "X-Timezone".to_owned(),
        message: "expected one IANA timezone name".to_owned(),
    }]))
}

fn contains_timestamps(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(contains_timestamps),
        Value::Object(fields) => {
            TIMESTAMPS.iter().any(|key| fields.contains_key(*key))
                || ["user", "roles"]
                    .iter()
                    .any(|key| fields.get(*key).is_some_and(contains_timestamps))
        }
        _ => false,
    }
}

fn localize(value: &mut Value, zone: &TimeZone) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(|value| localize(value, zone)),
        Value::Object(fields) => {
            for name in ["user", "roles"] {
                if let Some(value) = fields.get_mut(name) {
                    localize(value, zone);
                }
            }
            let mut has_time = false;
            for name in TIMESTAMPS {
                let local = match fields.get_mut(*name) {
                    Some(Value::Null) => Value::Null,
                    Some(Value::String(text)) => {
                        let Ok(utc) = text.parse::<Timestamp>() else {
                            continue;
                        };
                        *text = utc.to_string();
                        Value::String(
                            DateTimePrinter::new()
                                .timestamp_with_offset_to_string(&utc, zone.to_offset(utc)),
                        )
                    }
                    _ => continue,
                };
                fields.insert(format!("{name}_local"), local);
                has_time = true;
            }
            if has_time {
                // User objects already use `timezone` for their saved preference.
                let key = if fields.contains_key("timezone") {
                    "render_timezone"
                } else {
                    "timezone"
                };
                fields.insert(
                    key.to_owned(),
                    Value::String(zone.iana_name().unwrap_or("UTC").to_owned()),
                );
            }
        }
        _ => {}
    }
}

async fn user_zone(state: &AppState, cookie: Option<HeaderValue>) -> Option<TimeZone> {
    let cookie = cookie.as_ref()?.to_str().ok()?;
    let access = cookies::get_cookie(
        cookie,
        cookies::CookieKind::AccessToken.name(state.config().auth.cookie_secure),
    )?;
    let claims = state.auth().verify_access_token(&access).ok()?;
    let user = state
        .auth()
        .find_user(claims.sub.parse().ok()?)
        .await
        .ok()??;
    (user.status == "active")
        .then(|| named_zone(&user.timezone))
        .flatten()
}

/// 站点默认时区的进程内缓存。
///
/// 公共客户端从不发送 `X-Timezone`，没有缓存时**每条含时间字段的响应**都要
/// 多一次 `SELECT site.default_timezone`。设置变更允许最多 30 秒后生效，
/// 因此不需要在 `PATCH /settings` 里显式失效。
const DEFAULT_ZONE_TTL: Duration = Duration::from_secs(30);

static DEFAULT_ZONE: Mutex<Option<(Instant, TimeZone)>> = Mutex::new(None);

async fn default_zone(state: &AppState) -> TimeZone {
    if let Ok(guard) = DEFAULT_ZONE.lock()
        && let Some((cached_at, zone)) = guard.as_ref()
        && cached_at.elapsed() < DEFAULT_ZONE_TTL
    {
        return zone.clone();
    }

    let zone = match catalog::default_timezone(state.db()).await {
        Ok(Some(zone)) => named_zone(&zone),
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(%error, "site timezone could not be loaded");
            return TimeZone::UTC;
        }
    }
    .unwrap_or(TimeZone::UTC);
    if let Ok(mut guard) = DEFAULT_ZONE.lock() {
        *guard = Some((Instant::now(), zone.clone()));
    }
    zone
}

pub(crate) async fn render(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if !request.uri().path().starts_with("/api/v1/") {
        return next.run(request).await;
    }
    let requested = match requested_zone(request.headers()) {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let cookie = if requested.is_none() {
        request.headers().get(header::COOKIE).cloned()
    } else {
        None
    };
    let (mut response, extracted) = USER_ZONE
        .scope(RefCell::new(None), async move {
            let response = next.run(request).await;
            (response, USER_ZONE.with(RefCell::take))
        })
        .await;

    response
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static("Cookie, X-Timezone"));
    if let Some(Payload(mut payload)) = response.extensions_mut().remove::<Payload>() {
        if let Some(data) = payload
            .get_mut("data")
            .filter(|data| contains_timestamps(data))
        {
            let zone = render_zone(&state, requested, extracted, cookie).await;
            localize(data, &zone);
        }
        *response.body_mut() = Body::from(json::escape_json_for_html(&payload.to_string()));
        response.headers_mut().remove(header::CONTENT_LENGTH);
    }
    response
}

async fn render_zone(
    state: &AppState,
    requested: Option<TimeZone>,
    extracted: Option<String>,
    cookie: Option<HeaderValue>,
) -> TimeZone {
    if let Some(zone) = requested {
        return zone;
    }
    let profile = match extracted {
        Some(profile) => named_zone(&profile),
        None => user_zone(state, cookie).await,
    };
    match profile {
        Some(zone) => zone,
        None => default_zone(state).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_daylight_saving_offsets_and_preserves_preferences() {
        let mut value = json!({
            "timezone": "Asia/Shanghai",
            "published_at": "2026-07-01T11:22:00Z",
            "created_at": "2026-01-01T11:22:00+00:00",
            "updated_at": null,
            "after": {"created_at": "2026-01-01T11:22:00Z"}
        });
        localize(&mut value, &TimeZone::get("Europe/Berlin").unwrap());
        assert_eq!(value["created_at"], "2026-01-01T11:22:00Z");
        assert_eq!(value["created_at_local"], "2026-01-01T12:22:00+01:00");
        assert_eq!(value["published_at_local"], "2026-07-01T13:22:00+02:00");
        assert!(value["updated_at_local"].is_null());
        assert_eq!(value["timezone"], "Asia/Shanghai");
        assert_eq!(value["render_timezone"], "Europe/Berlin");
        assert_eq!(value["after"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn normalizes_offset_input_and_preserves_microseconds_in_utc() {
        let mut value = json!({"created_at": "2026-01-01T00:00:00.123456+08:00"});
        localize(&mut value, &named_zone("UTC").unwrap());
        assert_eq!(value["created_at"], "2025-12-31T16:00:00.123456Z");
        assert_eq!(
            value["created_at_local"],
            "2025-12-31T16:00:00.123456+00:00"
        );
        assert_eq!(value["timezone"], "UTC");
    }

    #[test]
    fn requires_iana_identifiers() {
        assert!(validate("Asia/Shanghai"));
        assert!(!validate("asia/shanghai"));
        assert!(!validate("+08:00"));
        assert!(!validate("CST-8"));
    }

    #[test]
    fn rejects_unknown_and_repeated_timezone_headers() {
        let mut headers = HeaderMap::new();
        assert_eq!(requested_zone(&headers).unwrap(), None);
        headers.insert("x-timezone", HeaderValue::from_static("Asia/Shanghai"));
        assert_eq!(
            requested_zone(&headers).unwrap(),
            Some(TimeZone::get("Asia/Shanghai").unwrap())
        );
        headers.append("x-timezone", HeaderValue::from_static("UTC"));
        assert!(requested_zone(&headers).is_err());
        headers.insert("x-timezone", HeaderValue::from_static("Mars/Olympus"));
        assert!(requested_zone(&headers).is_err());
    }
}
