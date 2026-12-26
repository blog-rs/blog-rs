use std::net::IpAddr;

use ipnet::IpNet;

use super::{ConfigError, Result, environment::split_csv};

/// Anthropic 官方爬虫 IP 网段（`ClaudeBot`、`Claude-SearchBot`、`Claude-User`）。
///
/// 来源：<https://claude.com/crawling/bots.json>（`creationTime: 2026-12-19T23:26:35Z`）。
pub const ANTHROPIC_CRAWLER_CIDRS: &[&str] = &[
    "216.73.216.0/22",
    "153.61.208.192/27",
    "34.152.124.140/32",
    "34.153.21.190/32",
    "34.162.27.34/32",
    "34.162.86.102/32",
    "34.162.90.102/32",
    "34.162.111.78/32",
    "34.162.153.71/32",
    "34.162.191.81/32",
    "34.162.230.222/32",
    "34.162.244.71/32",
    "34.186.252.4/32",
    "136.79.143.251/32",
    "136.83.20.215/32",
];

/// 返回默认内置的访问黑名单网段列表。
#[must_use]
pub fn default_blocked_ips() -> Vec<IpNet> {
    ANTHROPIC_CRAWLER_CIDRS
        .iter()
        .filter_map(|cidr| cidr.parse::<IpNet>().ok())
        .collect()
}

/// 解析逗号分隔的单个 IP 或 CIDR 列表（单个 IP 自动转换为 `/32` 或 `/128`）。
pub(super) fn parse_ip_or_cidrs(raw: &str, key: &str) -> Result<Vec<IpNet>> {
    split_csv(raw)
        .into_iter()
        .map(|item| {
            item.parse::<IpNet>()
                .or_else(|_| {
                    item.parse::<IpAddr>()
                        .map(|ip| IpNet::from(ip.to_canonical()))
                })
                .map_err(|e| ConfigError::Invalid {
                    key: key.to_owned(),
                    reason: format!("`{item}` is not a valid IP or CIDR: {e}"),
                })
        })
        .collect()
}
