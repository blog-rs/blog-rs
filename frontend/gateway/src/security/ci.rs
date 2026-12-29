use http::{HeaderMap, Method, header};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const HEADER: &str = "x-blog-ci-token";

fn public_content(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/settings" | "/api/v1/articles" | "/api/v1/categories" | "/api/v1/pages"
    ) || ["/api/v1/articles/", "/api/v1/pages/"]
        .iter()
        .any(|prefix| {
            path.strip_prefix(prefix).is_some_and(|slug| {
                (1..=128).contains(&slug.len())
                    && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        })
}

// Only a single credential on a sessionless GET is eligible. The token grants
// no access rights and cannot be combined with any user's login.
pub fn verified(method: &Method, path: &str, headers: &HeaderMap, digest: Option<&str>) -> bool {
    let Some(expected) = digest else {
        return false;
    };
    if method != Method::GET
        || !public_content(path)
        || headers.contains_key(header::COOKIE)
        || headers.contains_key(header::AUTHORIZATION)
    {
        return false;
    }
    let mut values = headers.get_all(HEADER).iter();
    let Some(raw) = values.next() else {
        return false;
    };
    let token = raw.as_bytes();
    if values.next().is_some() || token.len() != 64 || !token.iter().all(u8::is_ascii_hexdigit) {
        return false;
    }
    let actual: String = Sha256::digest(token)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    actual.as_bytes().ct_eq(expected.as_bytes()).into()
}

pub struct BuildAccess {
    pub digest: Option<String>,
    pub limit: u32,
}

impl BuildAccess {
    pub fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        let digest = std::env::var("BLOG_CI_TOKEN_SHA256")
            .ok()
            .filter(|s| !s.is_empty());
        if let Some(hash) = &digest
            && (hash.len() != 64
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        {
            return Err("BLOG_CI_TOKEN_SHA256 must be a lowercase SHA-256 hex digest".into());
        }
        let limit = std::env::var("BLOG_CI_READS_PER_MINUTE")
            .unwrap_or_else(|_| "1200".into())
            .parse()?;
        if !(1..=60000).contains(&limit) {
            return Err("BLOG_CI_READS_PER_MINUTE must be in 1..=60000".into());
        }
        Ok(Self { digest, limit })
    }
}
