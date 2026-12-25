//! Gateway-level anti-scraping, anti-hotlinking, exploit defense, and rate limiting.

use http::{HeaderMap, Method, header};
mod exploit;
mod rate_limit;
#[cfg(test)]
mod tests;
pub use exploit::check_exploit;
pub use rate_limit::RateLimiter;

const ALLOWED_SEARCH_BOTS: &[&str] = &[
    "googlebot",
    "bingbot",
    "duckduckbot",
    "applebot",
    "baiduspider",
    "yandexbot",
    "sogou",
    "360spider",
    "slurp",
];

const DEFAULT_BLOCKED_AGENTS: &[&str] = &[
    // Exploit & vulnerability scanners
    "sqlmap",
    "nikto",
    "nmap",
    "masscan",
    "nuclei",
    "gobuster",
    "dirbuster",
    "wfuzz",
    "ffuf",
    "wpscan",
    "acunetix",
    "nessus",
    "openvas",
    "zgrab",
    "censys",
    // Aggressive scrapers & AI training bots
    "scrapy",
    "httrack",
    "webcopier",
    "teleport",
    "libwww-perl",
    "bytespider",
    "gptbot",
    "ccbot",
    "amazonbot",
    "petalbot",
    "semrushbot",
    "ahrefsbot",
    "mj12bot",
    "dotbot",
    "dataforseobot",
    "barkrowler",
];

// Keep these in sync with the site's robots.txt directives.
const ANTHROPIC_BOTS: &[&str] = &[
    "claudebot",
    "claude-user",
    "claude-searchbot",
    "claude-web",
    "anthropic-ai",
];

#[derive(Debug, Clone)]
pub struct SecurityPolicy {
    pub anti_scrape: bool,
    pub blocked_agents: Vec<String>,
    pub allow_empty_referer: bool,
    pub allowed_referers: Vec<String>,
    pub rate_limit_per_min: u32,
    pub sensitive_rate_limit_per_min: u32,
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            anti_scrape: true,
            blocked_agents: DEFAULT_BLOCKED_AGENTS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            allow_empty_referer: true,
            allowed_referers: Vec::new(),
            rate_limit_per_min: 300,
            sensitive_rate_limit_per_min: 120,
        }
    }
}

impl SecurityPolicy {
    pub fn from_env() -> Self {
        let mut policy = Self::default();
        if let Ok(raw) = std::env::var("BLOG_GATEWAY_ANTI_SCRAPE") {
            policy.anti_scrape = !matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off"
            );
        }
        if let Ok(extra) = std::env::var("BLOG_GATEWAY_BLOCKED_UA") {
            for token in extra.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                policy.blocked_agents.push(token.to_ascii_lowercase());
            }
        }
        if let Ok(raw) = std::env::var("BLOG_GATEWAY_ALLOW_EMPTY_REFERER") {
            policy.allow_empty_referer = !matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off"
            );
        }
        if let Ok(allowed) = std::env::var("BLOG_GATEWAY_ALLOWED_REFERERS") {
            policy.allowed_referers = allowed
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter_map(normalize_host_or_origin)
                .collect();
        }
        if let Ok(limit) = std::env::var("BLOG_GATEWAY_RATE_LIMIT_PER_MIN")
            && let Ok(parsed) = limit.trim().parse::<u32>()
        {
            policy.rate_limit_per_min = parsed;
            if parsed > 0 {
                policy.sensitive_rate_limit_per_min =
                    parsed.min(policy.sensitive_rate_limit_per_min);
            }
        }
        policy
    }

    pub fn is_blocked_user_agent(&self, method: &Method, path: &str, headers: &HeaderMap) -> bool {
        if !self.anti_scrape {
            return false;
        }
        let reads_robots = path == "/robots.txt" && matches!(*method, Method::GET | Method::HEAD);
        // UA 由客户端自报。逐个检查，不因同时声明 Googlebot 而绕过黑名单。
        headers.get_all(header::USER_AGENT).iter().any(|value| {
            let ua = String::from_utf8_lossy(value.as_bytes()).to_ascii_lowercase();
            if ANTHROPIC_BOTS.iter().any(|token| ua.contains(token)) {
                return !reads_robots
                    || self.blocked_agents.iter().any(|needle| ua.contains(needle));
            }
            !ALLOWED_SEARCH_BOTS.iter().any(|bot| ua.contains(bot))
                && self.blocked_agents.iter().any(|needle| ua.contains(needle))
        })
    }

    pub fn check_hotlink(&self, path: &str, headers: &HeaderMap) -> bool {
        if !is_hotlink_protected_path(path) {
            return true;
        }
        if let Some(site) = headers
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            && site.eq_ignore_ascii_case("cross-site")
        {
            return false;
        }
        let referer = headers
            .get(header::REFERER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty());

        let Some(referer) = referer else {
            return self.allow_empty_referer;
        };
        let Some(ref_host) = extract_host(referer) else {
            return false;
        };
        if let Some(req_host) = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .and_then(normalize_host_or_origin)
            && ref_host == req_host
        {
            return true;
        }
        self.allowed_referers.contains(&ref_host)
    }
}

pub fn is_hotlink_protected_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("/api/v1/media/")
        || lower.starts_with("/butterfly/")
        || lower.starts_with("/fonts/")
    {
        return true;
    }
    const MEDIA_EXTS: &[&str] = &[
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".avif", ".woff2", ".woff",
    ];
    // Allow social preview cards to fetch /og-default.png from any referrer.
    if lower == "/og-default.png" {
        return false;
    }
    MEDIA_EXTS.iter().any(|ext| lower.ends_with(ext))
}

pub fn is_noindex_frontend_path(path: &str) -> bool {
    path == "/admin"
        || path.starts_with("/admin/")
        || path == "/out"
        || path.starts_with("/out/")
        || path == "/en/out"
        || path.starts_with("/en/out/")
        || path == "/search"
        || path.starts_with("/search/")
        || path == "/en/search"
        || path.starts_with("/en/search/")
}

pub fn is_scrape_sensitive_path(path: &str) -> bool {
    path.starts_with("/api/v1/articles")
        || path.starts_with("/api/v1/media/")
        || path == "/search"
        || path.starts_with("/search/")
        || path == "/en/search"
        || path.starts_with("/en/search/")
}

fn normalize_host_or_origin(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        extract_host(trimmed)
    } else {
        let host = trimmed.split('/').next()?.trim();
        if host.is_empty() {
            None
        } else {
            Some(host.to_ascii_lowercase())
        }
    }
}

fn extract_host(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(authority.to_ascii_lowercase())
}
