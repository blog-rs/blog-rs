//! Runtime XML for the public site, including empty sites.

use crate::api::AppState;
use crate::error::AppError;
use crate::repo::{catalog, feeds};
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use std::fmt::Write;

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\u{9}' | '\n' | '\r' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(c),
        }
    }
    out
}

fn xml(body: String, kind: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-store"),
        ],
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{body}\n"),
    )
        .into_response()
}

fn setting<'a>(settings: &'a [catalog::SettingRow], key: &str) -> &'a str {
    settings
        .iter()
        .find(|s| s.key == key)
        .and_then(|s| s.value.as_str())
        .unwrap_or_default()
}

fn base_url(state: &AppState, settings: &[catalog::SettingRow]) -> String {
    let origin = state
        .config()
        .auth
        .site_origin()
        .unwrap_or_else(|| setting(settings, "site.base_url"));
    escape(origin.trim_end_matches('/'))
}

/// Latest Chinese articles.
#[utoipa::path(
    get,
    path = "/rss.xml",
    tag = "articles",
    responses((status = 200, description = "Chinese RSS", body = String, content_type = "application/rss+xml"))
)]
pub async fn rss(State(state): State<AppState>) -> Result<Response, AppError> {
    feed(&state, "zh-CN", "").await
}

/// Latest English articles.
#[utoipa::path(
    get,
    path = "/en/rss.xml",
    tag = "articles",
    responses((status = 200, description = "English RSS", body = String, content_type = "application/rss+xml"))
)]
pub async fn english_rss(State(state): State<AppState>) -> Result<Response, AppError> {
    feed(&state, "en", "/en").await
}

async fn feed(state: &AppState, locale: &str, prefix: &str) -> Result<Response, AppError> {
    let settings = catalog::list_settings(state.db())
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    let base = base_url(state, &settings);
    let title = escape(setting(&settings, "site.title"));
    let description = match setting(&settings, "site.description") {
        "" if locale == "en" => "Latest articles".to_owned(),
        "" => "最新文章的 RSS 订阅源。".to_owned(),
        value => escape(value),
    };
    let mut body = format!(
        r#"<rss version="2.0"><channel><title>{title}</title><link>{base}{prefix}/</link><description>{description}</description><language>{locale}</language>"#
    );
    let items = feeds::latest(state.db(), locale)
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    for item in items {
        let link = format!("{base}{prefix}/articles/{}", escape(&item.slug));
        let _ = write!(
            body,
            "<item><title>{}</title><link>{link}</link><guid>{link}</guid><pubDate>{}</pubDate><description>{}</description>",
            escape(&item.title),
            item.published.to_jiff().strftime("%a, %d %b %Y %T +0000"),
            escape(item.summary.as_deref().unwrap_or_default())
        );
        if let Some(category) = item.category {
            let _ = write!(body, "<category>{}</category>", escape(&category));
        }
        body.push_str("</item>");
    }
    body.push_str("</channel></rss>");
    Ok(xml(body, "application/rss+xml; charset=utf-8"))
}

/// Sitemap index and numbered parts share the same public dataset.
#[utoipa::path(
    get,
    path = "/sitemap-{file}",
    tag = "articles",
    params(("file" = String, Path, description = "index.xml or a numbered part such as 0.xml")),
    responses(
        (status = 200, description = "Sitemap index or URL set", body = String, content_type = "application/xml"),
        (status = 404, description = "Unknown part")
    )
)]
pub async fn sitemap(
    State(state): State<AppState>,
    Path(file): Path<String>,
) -> Result<Response, AppError> {
    let part = sitemap_part(&file)?;
    let rows = feeds::sitemap(state.db(), part)
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    let total = rows.first().ok_or(AppError::NotFound)?.total;
    let settings = catalog::list_settings(state.db())
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    let base = base_url(&state, &settings);
    let namespace = "http://www.sitemaps.org/schemas/sitemap/0.9";
    let mut body;
    if part.is_none() {
        body = format!(r#"<sitemapindex xmlns="{namespace}">"#);
        for n in 0..=(total - 1) / feeds::PART_SIZE {
            let _ = write!(body, "<sitemap><loc>{base}/sitemap-{n}.xml</loc></sitemap>");
        }
        body.push_str("</sitemapindex>");
    } else {
        body =
            format!(r#"<urlset xmlns="{namespace}" xmlns:xhtml="http://www.w3.org/1999/xhtml">"#);
        for row in rows {
            let _ = write!(body, "<url><loc>{base}{}</loc>", escape(&row.path));
            if let Some(at) = row.updated {
                let _ = write!(body, "<lastmod>{}</lastmod>", at.to_jiff());
            }
            if let Some(path) = row.alternate {
                let path = escape(&path);
                let english = if path == "/" {
                    "/en".to_owned()
                } else {
                    format!("/en{path}")
                };
                for (lang, url) in [("zh-CN", path), ("en", english)] {
                    let _ = write!(
                        body,
                        r#"<xhtml:link rel="alternate" hreflang="{lang}" href="{base}{url}"/>"#
                    );
                }
            }
            body.push_str("</url>");
        }
        body.push_str("</urlset>");
    }
    Ok(xml(body, "application/xml; charset=utf-8"))
}

fn sitemap_part(file: &str) -> Result<Option<u32>, AppError> {
    let part = match file.strip_suffix(".xml") {
        Some("index") => None,
        Some(value) if value.bytes().all(|c| c.is_ascii_digit()) => {
            Some(value.parse::<u32>().map_err(|_| AppError::NotFound)?)
        }
        _ => return Err(AppError::NotFound),
    };
    Ok(part)
}
