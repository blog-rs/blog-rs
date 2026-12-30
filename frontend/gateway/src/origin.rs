//! Rebase only URL attributes emitted by the static layout. Neither the
//! request Host nor user content is a source of canonical metadata.
use http::Uri;

pub fn configured() -> Result<Option<String>, Box<dyn std::error::Error>> {
    let Some(raw) = std::env::var("BLOG_PUBLIC_BASE_URL")
        .ok()
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };
    let origin = raw.trim_end_matches('/');
    if !valid_origin(origin) {
        return Err("BLOG_PUBLIC_BASE_URL must be an HTTP(S) origin".into());
    }
    Ok(Some(origin.to_owned()))
}

fn valid_origin(raw: &str) -> bool {
    let Ok(uri) = raw.parse::<Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri.path() == "/"
        && uri.query().is_none()
        && !raw.contains(['@', '#'])
        && !matches!(authority.host(), "" | ".")
        && authority
            .as_str()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        && (authority.as_str() == authority.host() || authority.port_u16().is_some())
}

pub fn apply(body: String, origin: Option<&str>, robots: bool) -> String {
    let Some(origin) = origin else {
        return body;
    };
    if robots {
        let mut result = String::new();
        for line in body.split_inclusive('\n') {
            if line.starts_with("Sitemap: ") {
                result.push_str(&format!("Sitemap: {origin}/sitemap-index.xml\n"));
            } else {
                result.push_str(line);
            }
        }
        return result;
    }
    let Some((head, content)) = body.split_once("</head>") else {
        return body;
    };
    let Some(old) = head
        .split_once(r#"<link rel="canonical" href=""#)
        .and_then(|(_, value)| value.split_once('"'))
        .and_then(|(url, _)| url.parse::<Uri>().ok())
    else {
        return body;
    };
    let (Some(scheme), Some(authority)) = (old.scheme_str(), old.authority()) else {
        return body;
    };
    let built = format!("{scheme}://{authority}");
    if built == origin {
        return body;
    }
    let head = head
        .replace(&format!("href=\"{built}/"), &format!("href=\"{origin}/"))
        .replace(
            &format!("content=\"{built}/"),
            &format!("content=\"{origin}/"),
        );
    let content = content.replacen(
        &format!("data-canonical-base=\"{built}\""),
        &format!("data-canonical-base=\"{origin}\""),
        1,
    );
    format!("{head}</head>{content}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_origins_and_no_paths_or_credentials() {
        for value in [
            "https://site.test",
            "http://127.0.0.1:4321/",
            "http://[::1]:4321",
        ] {
            assert!(valid_origin(value), "{value}");
        }
        for value in [
            "http://",
            "https://site.test/a",
            "https://u:p@site.test",
            "https://x?y",
            "https://x#y",
            "https://site.test:98765",
            "javascript:site",
        ] {
            assert!(!valid_origin(value), "{value}");
        }
    }
    #[test]
    fn only_changes_layout_urls() {
        let input = r#"<head><link rel="canonical" href="https://old.test/en"><meta property="og:image" content="https://old.test/i"></head><div data-canonical-base="https://old.test"><a href="https://old.test/page">text</a></div>"#;
        let html = apply(input.to_owned(), Some("https://new.test"), false);
        assert_eq!(html.matches("https://new.test").count(), 3);
        assert!(html.contains("https://old.test/page"));
    }
}
