//! Browser-trust fence defending the local HTTP API from DNS rebinding and
//! cross-site browser requests.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Whether a normalized URL hostname names loopback. IPv6 literals retain brackets.
pub fn is_loopback_hostname(hostname: &str) -> bool {
    if hostname.eq_ignore_ascii_case("localhost") || hostname == "[::1]" {
        return true;
    }
    let parts: Vec<&str> = hostname.split('.').collect();
    parts.len() == 4
        && parts[0] == "127"
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u8>().is_ok()
        })
}

/// Request headers in lowercase-keyed normalized form.
#[derive(Clone, Debug, Default)]
pub struct ConnectionTrustRequest {
    pub headers: HashMap<String, String>,
    pub method: Option<String>,
    pub url: Option<String>,
    pub aborted: bool,
    pub socket_destroyed: bool,
}

impl ConnectionTrustRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

/// Validate one configured trustedHosts entry. It must be a bare host[:port]
/// authority in canonical form; URL rewriting is a loud configuration error.
pub fn assert_trusted_authority(entry: &str) -> Result<(), String> {
    let canonical = canonical_authority(entry).ok_or_else(|| {
        format!(
            "client-connection: trustedHosts entry {entry:?} is not a bare host[:port] authority"
        )
    })?;
    if canonical == entry.to_ascii_lowercase() {
        Ok(())
    } else {
        Err(format!(
            "client-connection: trustedHosts entry {entry:?} is not a bare host[:port] authority"
        ))
    }
}

/// Whether a validated authority names a non-loopback remote host.
pub fn is_remote_authority(entry: &str) -> bool {
    parse_host_port(entry).is_none_or(|(host, _)| !is_loopback_hostname(&host))
}

fn parse_host_port(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.trim() != authority
        || authority.is_empty()
        || authority.contains('/')
        || authority.contains('@')
    {
        return None;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = format!("[{}]", &rest[..end]);
        let tail = &rest[end + 1..];
        if tail.is_empty() {
            (host, None)
        } else if let Some(port) = tail.strip_prefix(':') {
            (host, Some(port.parse().ok()?))
        } else {
            return None;
        }
    } else if authority.matches(':').count() == 1 {
        let (host, port) = authority.split_once(':')?;
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (host.to_ascii_lowercase(), Some(port.parse().ok()?))
    } else if authority.contains(':') {
        // Unbracketed IPv6 is intentionally non-canonical.
        return None;
    } else {
        (authority.to_ascii_lowercase(), None)
    };
    if host.is_empty() || host.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    Some((host, port))
}

fn canonical_authority(entry: &str) -> Option<String> {
    let (host, port) = parse_host_port(entry)?;
    Some(match port {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

fn authority_matches(entry: &str, host: &str, port: Option<u16>) -> bool {
    let Some((entry_host, entry_port)) = parse_host_port(entry) else {
        return false;
    };
    if entry_host != host {
        return false;
    }
    entry_port.is_none() || entry_port == port
}

fn is_bind_address(host: &str, bind_host: Option<&str>) -> bool {
    let Some(bind) = bind_host else {
        return false;
    };
    let address = bind.split('%').next().unwrap_or(bind);
    let normalized = if address.contains(':') && !address.starts_with('[') {
        format!("[{address}]")
    } else {
        address.to_owned()
    };
    normalized.eq_ignore_ascii_case(host)
}

fn split_origin(origin: &str) -> Option<(String, String, Option<u16>)> {
    let scheme = origin.split_once("://")?.0;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = &origin[scheme.len() + 3..];
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = parse_host_port(authority)?;
    Some((scheme.to_owned(), host, port))
}

/// Decide whether one request satisfies the deployment source policy.
pub fn is_trusted_api_request(
    request: &ConnectionTrustRequest,
    trusted_hosts: &[String],
    bind_host: Option<&str>,
) -> bool {
    let Some(host_header) = request.header("host") else {
        return false;
    };
    let Some((host, port)) = parse_host_port(host_header) else {
        return false;
    };
    if !is_loopback_hostname(&host)
        && !trusted_hosts
            .iter()
            .any(|entry| authority_matches(entry, &host, port))
        && !is_bind_address(&host, bind_host)
    {
        return false;
    }
    if request.header("sec-fetch-site") == Some("cross-site") {
        return false;
    }
    let Some(origin) = request.header("origin") else {
        return true;
    };
    let Some((_, origin_host, origin_port)) = split_origin(origin) else {
        return false;
    };
    origin_host == host && origin_port == port
}

/// Recovery timing for generation readiness and automatic reconnection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConnectionRecoveryConfig {
    pub backoff_base_ms: u64,
    pub backoff_factor: f64,
    pub backoff_max_ms: u64,
    pub generation_ready_warn_ms: u64,
    pub generation_ready_timeout_ms: u64,
}

impl Default for ConnectionRecoveryConfig {
    fn default() -> Self {
        Self {
            backoff_base_ms: 500,
            backoff_factor: 2.0,
            backoff_max_ms: 10_000,
            generation_ready_warn_ms: 3_000,
            generation_ready_timeout_ms: 15_000,
        }
    }
}

impl ConnectionRecoveryConfig {
    pub fn validate(self) -> Result<Self, String> {
        const MAX: u64 = 2_147_483_647;
        if self.backoff_base_ms == 0
            || self.backoff_base_ms > MAX
            || self.backoff_max_ms == 0
            || self.backoff_max_ms > MAX
            || self.generation_ready_warn_ms == 0
            || self.generation_ready_warn_ms > MAX
            || self.generation_ready_timeout_ms == 0
            || self.generation_ready_timeout_ms > MAX
            || !self.backoff_factor.is_finite()
            || self.backoff_factor < 1.0
        {
            return Err("connection recovery timing is outside the accepted timer range".into());
        }
        Ok(self)
    }

    pub fn backoff_cap(&self, attempt: u32) -> u64 {
        let exponent = attempt.saturating_sub(1) as i32;
        (self.backoff_base_ms as f64 * self.backoff_factor.powi(exponent))
            .min(self.backoff_max_ms as f64) as u64
    }
}
