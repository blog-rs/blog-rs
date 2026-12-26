//! IP and CIDR access blacklist plus trusted-proxy client IP resolution.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use http::HeaderMap;

/// Anthropic official crawler IP ranges (`ClaudeBot`, `Claude-SearchBot`, `Claude-User`).
///
/// Source: <https://claude.com/crawling/bots.json> (`creationTime: 2026-12-19T23:26:35Z`).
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpCidr {
    V4 { network: u32, mask: u32 },
    V6 { network: u128, mask: u128 },
}

impl IpCidr {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if let Some((addr_part, prefix_part)) = trimmed.split_once('/') {
            let prefix = prefix_part.trim().parse::<u8>().ok()?;
            match addr_part.trim().parse::<IpAddr>().ok()? {
                IpAddr::V4(v4) => Self::v4(v4, prefix),
                IpAddr::V6(v6) => Self::v6(v6, prefix),
            }
        } else {
            match trimmed.parse::<IpAddr>().ok()?.to_canonical() {
                IpAddr::V4(v4) => Self::v4(v4, 32),
                IpAddr::V6(v6) => Self::v6(v6, 128),
            }
        }
    }

    pub fn contains(self, ip: IpAddr) -> bool {
        match (self, ip.to_canonical()) {
            (Self::V4 { network, mask }, IpAddr::V4(v4)) => (u32::from(v4) & mask) == network,
            (Self::V6 { network, mask }, IpAddr::V6(v6)) => (u128::from(v6) & mask) == network,
            _ => false,
        }
    }

    fn v4(addr: Ipv4Addr, prefix: u8) -> Option<Self> {
        if prefix > 32 {
            return None;
        }
        let mask = if prefix == 0 {
            0
        } else {
            !0u32 << (32 - prefix)
        };
        Some(Self::V4 {
            network: u32::from(addr) & mask,
            mask,
        })
    }

    fn v6(addr: Ipv6Addr, prefix: u8) -> Option<Self> {
        if prefix > 128 {
            return None;
        }
        let mask = if prefix == 0 {
            0
        } else {
            !0u128 << (128 - prefix)
        };
        Some(Self::V6 {
            network: u128::from(addr) & mask,
            mask,
        })
    }
}

pub fn default_blocked_ips() -> Vec<IpCidr> {
    ANTHROPIC_CRAWLER_CIDRS
        .iter()
        .filter_map(|cidr| IpCidr::parse(cidr))
        .collect()
}

pub fn parse_cidr_list(raw: &str, env_key: &str) -> Result<Vec<IpCidr>, String> {
    let mut result = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some(cidr) = IpCidr::parse(item) else {
            return Err(format!("{env_key} contains invalid IP or CIDR: `{item}`"));
        };
        result.push(cidr);
    }
    Ok(result)
}

/// Resolve the effective client IP from the direct TCP peer and optional trusted proxies.
///
/// Only trusts `X-Forwarded-For` when `trusted_proxies` is non-empty and the hop is trusted,
/// walking right-to-left until the first untrusted address.
pub fn resolve_client_ip(headers: &HeaderMap, trusted_proxies: &[IpCidr], peer: IpAddr) -> IpAddr {
    let peer = peer.to_canonical();
    if trusted_proxies.is_empty() {
        return peer;
    }
    let is_trusted = |ip: IpAddr| trusted_proxies.iter().any(|cidr| cidr.contains(ip));
    let mut client = peer;
    for value in headers.get_all("x-forwarded-for").iter().rev() {
        if !is_trusted(client) {
            return client;
        }
        let Ok(value) = value.to_str() else {
            return peer;
        };
        for hop in value.rsplit(',') {
            if !is_trusted(client) {
                return client;
            }
            let Ok(address) = hop.trim().parse::<IpAddr>() else {
                return peer;
            };
            client = address.to_canonical();
        }
    }
    client
}
