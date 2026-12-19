use crate::article;
pub(crate) fn is_upstream(path: &str) -> bool {
    path == "/api/v1"
        || path.starts_with("/api/v1/")
        || matches!(path, "/rss.xml" | "/en/rss.xml" | "/sitemap-index.xml")
        || path
            .strip_prefix("/sitemap-")
            .and_then(|name| name.strip_suffix(".xml"))
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
}

pub(crate) fn public_shell(path: &str) -> Option<&'static str> {
    if path.starts_with("//") {
        return None;
    }
    let path = path.trim_end_matches('/');
    let (path, shell) = if path == "/en" {
        ("", "en/app/index.html")
    } else if let Some(path) = path.strip_prefix("/en/") {
        (path, "en/app/index.html")
    } else {
        (path.trim_start_matches('/'), "app/index.html")
    };
    match path {
        "" | "articles" | "categories" | "archive" | "search" => Some(shell),
        _ => {
            let (section, slug) = path.split_once('/')?;
            (matches!(section, "articles" | "categories" | "pages") && article::valid_slug(slug))
                .then_some(shell)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_and_sitemap_parts_reach_the_live_backend() {
        for path in [
            "/rss.xml",
            "/en/rss.xml",
            "/sitemap-index.xml",
            "/sitemap-0.xml",
            "/sitemap-10.xml",
        ] {
            assert!(is_upstream(path), "{path}");
        }
        assert!(!is_upstream("/other.xml"));
        assert!(!is_upstream("/sitemap-other.xml"));
    }

    #[test]
    fn matches_api_v1_namespace_only_and_hides_ops() {
        assert!(is_upstream("/api/v1/articles"));
        assert!(!is_upstream("/apiary"));
        assert!(!is_upstream("/metrics"));
        assert!(!is_upstream("/healthz"));
        assert!(!is_upstream("/readyz"));
        assert!(!is_upstream("/openapi.json"));
    }

    #[test]
    fn shell_routes_respect_language_and_exclude_assets() {
        assert_eq!(public_shell("/"), Some("app/index.html"));
        assert_eq!(public_shell("/en"), Some("en/app/index.html"));
        assert_eq!(public_shell("/en/articles/post"), Some("en/app/index.html"));
        assert_eq!(public_shell("/pages/about/"), Some("app/index.html"));
        for path in [
            "/admin/unknown",
            "/articles/missing.js",
            "/sitemap-99.xml",
            "/en/rss.xml",
            "/articles/post/extra",
        ] {
            assert_eq!(public_shell(path), None, "{path}");
        }
    }
}
