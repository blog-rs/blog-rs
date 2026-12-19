use super::{ConfigError, Environment, IpNet, Result};

impl Environment {
    pub(super) fn parse(raw: &str) -> Result<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "dev" | "development" | "local" => Ok(Self::Dev),
            "staging" | "stage" => Ok(Self::Staging),
            "prod" | "production" => Ok(Self::Prod),
            other => Err(ConfigError::Invalid {
                key: "BLOG_ENV".to_owned(),
                reason: format!("only dev/staging/prod is supported, got `{other}`"),
            }),
        }
    }
}

pub(super) fn opt_env(key: &str) -> Option<String> {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => Some(v),
        _ => None,
    }
}

pub(super) fn env_or(key: &str, default: &str) -> String {
    opt_env(key).unwrap_or_else(|| default.to_owned())
}

pub(super) fn bool_env(key: &str, default: bool) -> Result<bool> {
    match opt_env(key) {
        None => Ok(default),
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            other => Err(ConfigError::Invalid {
                key: key.to_owned(),
                reason: format!("expected a boolean (true/false/1/0), got `{other}`"),
            }),
        },
    }
}

pub(super) fn u64_env(key: &str, default: u64) -> Result<u64> {
    match opt_env(key) {
        None => Ok(default),
        Some(raw) => raw.parse::<u64>().map_err(|e| ConfigError::Invalid {
            key: key.to_owned(),
            reason: e.to_string(),
        }),
    }
}

pub(super) fn u32_env(key: &str, default: u32) -> Result<u32> {
    match opt_env(key) {
        None => Ok(default),
        Some(raw) => raw.parse::<u32>().map_err(|e| ConfigError::Invalid {
            key: key.to_owned(),
            reason: e.to_string(),
        }),
    }
}

pub(super) fn usize_env(key: &str, default: usize) -> Result<usize> {
    match opt_env(key) {
        None => Ok(default),
        Some(raw) => raw.parse::<usize>().map_err(|e| ConfigError::Invalid {
            key: key.to_owned(),
            reason: e.to_string(),
        }),
    }
}

pub(super) fn split_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub(super) fn parse_cidrs(raw: &str, key: &str) -> Result<Vec<IpNet>> {
    split_csv(raw)
        .into_iter()
        .map(|item| {
            item.parse::<IpNet>().map_err(|e| ConfigError::Invalid {
                key: key.to_owned(),
                reason: format!("`{item}` is not a valid CIDR: {e}"),
            })
        })
        .collect()
}
