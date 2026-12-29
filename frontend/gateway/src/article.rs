//! Fetch only the anonymous representation. Never forward session cookies to the metadata request.
use std::time::Duration;

use http::{Request, StatusCode, header};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use serde::Deserialize;

const SEO_START_MARKER: &str = "<!--blog:seo-head:start-->";
const SEO_END_MARKER: &str = "<!--blog:seo-head:end-->";

#[derive(Deserialize)]
pub struct Article {
    slug: String,
    title: String,
    summary: Option<String>,
    locale: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct Envelope {
    data: Article,
}

pub enum Lookup {
    Found(Article),
    Exists,
    Throttled,
    Missing,
    Moved(String),
    Unavailable,
}

pub fn valid_slug(slug: &str) -> bool {
    (1..=128).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[derive(Clone, Copy)]
pub struct Detail<'a> {
    pub prefix: &'a str,
    pub section: &'a str,
    pub slug: &'a str,
}

pub fn route(path: &str) -> Option<Detail<'_>> {
    let (prefix, rest) = path
        .strip_prefix("/en/")
        .map_or(("", path.strip_prefix('/')?), |rest| ("/en", rest));
    let (section, slug) = rest.split_once('/')?;
    (matches!(section, "articles" | "pages" | "categories") && valid_slug(slug)).then_some(Detail {
        prefix,
        section,
        slug,
    })
}

pub async fn lookup(
    upstream: &str,
    detail: Detail<'_>,
    client: Option<std::net::IpAddr>,
) -> Lookup {
    match tokio::time::timeout(Duration::from_secs(4), fetch(upstream, detail, client)).await {
        Ok(Ok(result)) => result,
        _ => Lookup::Unavailable,
    }
}

async fn fetch(
    upstream: &str,
    detail: Detail<'_>,
    client: Option<std::net::IpAddr>,
) -> Result<Lookup, Box<dyn std::error::Error + Send + Sync>> {
    let stream = tokio::net::TcpStream::connect(upstream).await?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let base = format!("/api/v1/{}/", detail.section);
    let uri = format!("{base}{}", detail.slug);
    let mut request = if detail.section == "articles" {
        Request::get(uri)
    } else {
        Request::head(uri)
    };
    if let Some(ip) = client {
        request = request.header("x-forwarded-for", ip.to_canonical().to_string());
    }
    let req = request
        .header(header::HOST, upstream)
        .header(header::CONNECTION, "close")
        .body(Empty::<Bytes>::new())?;
    let response = sender.send_request(req).await?;
    match response.status() {
        StatusCode::TOO_MANY_REQUESTS => Ok(Lookup::Throttled),
        StatusCode::OK if detail.section != "articles" => Ok(Lookup::Exists),
        StatusCode::OK => {
            let bytes = Limited::new(response.into_body(), 4 * 1024 * 1024)
                .collect()
                .await?
                .to_bytes();
            let article = serde_json::from_slice::<Envelope>(&bytes)?.data;
            if !valid_slug(&article.slug) {
                return Ok(Lookup::Unavailable);
            }
            Ok(Lookup::Found(article))
        }
        StatusCode::NOT_FOUND => Ok(Lookup::Missing),
        StatusCode::MOVED_PERMANENTLY => {
            let target = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix(&base))
                .filter(|s| valid_slug(s) && *s != detail.slug);
            Ok(target.map_or(Lookup::Unavailable, |s| Lookup::Moved(s.to_owned())))
        }
        _ => Ok(Lookup::Unavailable),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Lookup {
    pub fn render(self, template: String) -> (StatusCode, String) {
        match self {
            Self::Found(article) => article
                .render(&template)
                .map_or((StatusCode::SERVICE_UNAVAILABLE, template), |html| {
                    (StatusCode::OK, html)
                }),
            Self::Exists => (StatusCode::OK, template),
            Self::Throttled => (StatusCode::TOO_MANY_REQUESTS, template),
            Self::Missing => (StatusCode::NOT_FOUND, template),
            _ => (StatusCode::SERVICE_UNAVAILABLE, template),
        }
    }
}

impl Article {
    fn render(&self, template: &str) -> Option<String> {
        // Prefer explicit SEO markers emitted by BaseLayout.astro, with fallback to legacy tags.
        let (before, head, after, uses_markers) =
            if let Some((before, rest)) = template.split_once(SEO_START_MARKER) {
                let (head, after) = rest.split_once(SEO_END_MARKER)?;
                (before, head, after, true)
            } else {
                let (before, rest) = template.split_once("<title>")?;
                let (head, after) = rest.split_once("<meta property=\"og:image\"")?;
                (before, head, after, false)
            };

        let canonical = head
            .split_once("<link rel=\"canonical\" href=\"")?
            .1
            .split_once('"')?
            .0;
        let origin = canonical
            .trim_end_matches('/')
            .strip_suffix("/en")
            .unwrap_or(canonical.trim_end_matches('/'));
        let site = if uses_markers {
            head.split_once("<title")?
                .1
                .split_once('>')?
                .1
                .split_once("</title>")?
                .0
        } else {
            head.split_once("</title>")?.0
        };
        let (prefix, locale) = if self.locale == "en" {
            ("/en", "en_US")
        } else {
            ("", "zh_CN")
        };
        let url = format!("{origin}{prefix}/articles/{}", self.slug);
        let title = escape(&self.title);
        let description = escape(
            self.summary
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.title),
        );
        let published_meta = self
            .published_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|t| {
                format!(
                    r#"<meta property="article:published_time" content="{}">"#,
                    escape(t)
                )
            })
            .unwrap_or_default();
        let modified_meta = self
            .updated_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|t| {
                format!(
                    r#"<meta property="article:modified_time" content="{}">"#,
                    escape(t)
                )
            })
            .unwrap_or_default();

        if uses_markers {
            Some(format!(
                r#"{before}{SEO_START_MARKER}<title>{title} · {site}</title><meta name="description" content="{description}"><link rel="canonical" href="{url}"><meta property="og:type" content="article"><meta property="og:site_name" content="{site}"><meta property="og:title" content="{title}"><meta property="og:description" content="{description}"><meta property="og:url" content="{url}"><meta property="og:locale" content="{locale}"><meta property="og:image" content="{origin}/og-default.png">{published_meta}{modified_meta}<meta name="twitter:card" content="summary_large_image"><meta name="twitter:title" content="{title}"><meta name="twitter:description" content="{description}"><meta name="twitter:image" content="{origin}/og-default.png">{SEO_END_MARKER}{after}"#
            ))
        } else {
            Some(format!(
                r#"{before}<title>{title} · {site}</title><meta name="description" content="{description}"><link rel="canonical" href="{url}"><meta property="og:type" content="article"><meta property="og:site_name" content="{site}"><meta property="og:title" content="{title}"><meta property="og:description" content="{description}"><meta property="og:url" content="{url}"><meta property="og:locale" content="{locale}">{published_meta}{modified_meta}<meta name="twitter:title" content="{title}"><meta name="twitter:description" content="{description}"><meta property="og:image"{after}"#
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_uses_content_language_and_escapes_text() {
        let shell = r#"<title>Blog</title><link rel="canonical" href="https://blog.test/en"><meta property="og:image" content="logo">"#;
        let article = Article {
            slug: "first".into(),
            title: "A & B <C>".into(),
            summary: Some("a \"quote\"".into()),
            locale: "zh-CN".into(),
            published_at: Some("2026-12-01T00:00:00Z".into()),
            updated_at: None,
        };
        let html = article.render(shell).unwrap();
        assert!(html.contains("A &amp; B &lt;C&gt;"));
        assert!(html.contains("a &quot;quote&quot;"));
        assert!(html.contains("https://blog.test/articles/first"));
        assert!(html.contains("article:published_time"));
        assert!(!html.contains("/en/"));
        assert!(html.ends_with("content=\"logo\">"));
    }

    #[test]
    fn metadata_prefers_explicit_seo_head_markers() {
        let shell = r#"<head><!--blog:seo-head:start--><title lang="zh-CN">Blog</title><link rel="canonical" href="https://blog.test/"><!--blog:seo-head:end--><link rel="icon" href="/favicon.svg"></head>"#;
        let article = Article {
            slug: "hello".into(),
            title: "Hello".into(),
            summary: Some("World".into()),
            locale: "en".into(),
            published_at: Some("2026-12-01T00:00:00Z".into()),
            updated_at: Some("2026-12-02T00:00:00Z".into()),
        };
        let html = article.render(shell).unwrap();
        assert!(html.contains("<title>Hello · Blog</title>"));
        assert!(html.contains("https://blog.test/en/articles/hello"));
        assert!(html.contains("twitter:title"));
        assert!(html.contains("article:modified_time"));
        assert!(html.ends_with("<link rel=\"icon\" href=\"/favicon.svg\"></head>"));
    }
}
