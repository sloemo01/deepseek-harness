//! Proxy policy resolution: the pure, transport-free half of the package.
//!
//! This port preserves the TypeScript matcher exactly: resolution precedence,
//! loopback protection, bypass-entry parsing, diagnostics, and the distinction
//! between an absent proxy slot and one whose value was rejected.

use std::collections::{BTreeMap, HashMap};

use dsh_prelude::serde::{Deserialize, Serialize};
use reqwest::Url;

/// Loopback entries merged into every policy's bypass list for environment
/// readers. `::1` and `[::1]` are both published because downstream matchers
/// disagree about the bare form.
pub const LOOPBACK_NO_PROXY: [&str; 4] = ["localhost", "127.0.0.1", "::1", "[::1]"];

/// Environment names owned by each policy field, lowercase first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyEnvNames {
    pub http_proxy: [&'static str; 2],
    pub https_proxy: [&'static str; 2],
    pub no_proxy: [&'static str; 2],
}

/// The environment names each policy field owns, lowercase first.
pub const POLICY_ENV_NAMES: PolicyEnvNames = PolicyEnvNames {
    http_proxy: ["http_proxy", "HTTP_PROXY"],
    https_proxy: ["https_proxy", "HTTPS_PROXY"],
    no_proxy: ["no_proxy", "NO_PROXY"],
};

/// Every proxy environment name, including the `ALL_PROXY` fallback that is
/// resolved but never written back.
pub const PROXY_ENV_NAMES: [&str; 8] = [
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "no_proxy",
    "NO_PROXY",
    "all_proxy",
    "ALL_PROXY",
];

/// The structural environment input used by resolution.
///
/// A closure returning `Option<String>` implements this automatically, as do
/// the standard string maps used by tests and small adapters. The clone is
/// deliberate: launch snapshots and process environments have different owner
/// types, while policy resolution needs only an immutable winning value.
pub trait EnvLookup {
    /// Resolve one variable name, returning the winning value when present.
    fn get(&self, name: &str) -> Option<String>;
}

impl<F> EnvLookup for F
where
    F: Fn(&str) -> Option<String>,
{
    fn get(&self, name: &str) -> Option<String> {
        self(name)
    }
}

impl EnvLookup for HashMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        self.get(name).cloned()
    }
}

impl EnvLookup for BTreeMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        self.get(name).cloned()
    }
}

/// Which layer supplied the winning proxy URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ProxySource {
    /// At least one scheme's proxy came from the environment.
    Env,
    /// Nothing is proxied.
    None,
}

/// One resolved outbound proxy policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ProxyPolicy {
    /// Proxy for `http:` origins, or absent for a direct connection.
    #[serde(rename = "httpProxy", skip_serializing_if = "Option::is_none", default)]
    pub http_proxy: Option<String>,
    /// Proxy for `https:` origins, or absent for a direct connection.
    #[serde(
        rename = "httpsProxy",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub https_proxy: Option<String>,
    /// Effective bypass list, already merged with [`LOOPBACK_NO_PROXY`].
    #[serde(rename = "noProxy")]
    pub no_proxy: String,
    /// Which layer supplied the winning proxy URL.
    pub source: ProxySource,
}

/// A policy that proxies nothing.
pub const DIRECT_POLICY: ProxyPolicy = ProxyPolicy {
    http_proxy: None,
    https_proxy: None,
    no_proxy: String::new(),
    source: ProxySource::None,
};

/// Why one candidate proxy value was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ProxyDiagnosticKind {
    /// A SOCKS or PAC-style URL this package cannot route.
    Socks,
    /// Anything unparseable or otherwise unsupported.
    Invalid,
}

/// One rejected candidate. Diagnostic messages name the variable, never the
/// value, because proxy URLs may carry credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ProxyDiagnostic {
    pub kind: ProxyDiagnosticKind,
    pub origin: String,
    pub message: String,
}

/// A resolved policy plus every candidate rejected on the way to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ProxyResolution {
    pub policy: ProxyPolicy,
    pub diagnostics: Vec<ProxyDiagnostic>,
}

/// ECMAScript White_Space plus Line_Terminator, including U+FEFF and
/// excluding U+0085. Rust's `char::is_whitespace` makes the opposite choice
/// for those two scalars, while both `String.trim()` and `\s` in the source
/// follow the ECMAScript set.
fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn trim_js(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

/// Read one environment name in undici's precedence order — lowercase first,
/// uppercase as fallback — treating a blank value as unset.
fn read_env<E: EnvLookup + ?Sized>(env: &E, lower: &str) -> Option<(String, String)> {
    let upper = lower.to_uppercase();
    for name in [lower, upper.as_str()] {
        let value = env.get(name).map(|value| trim_js(&value).to_string());
        if let Some(value) = value {
            if !value.is_empty() {
                return Some((value, name.to_string()));
            }
        }
    }
    None
}

/// What one environment variable supplied. A rejected slot is distinct from
/// an absent one so it blocks every fallback for that scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProxyCandidate {
    Accepted(String),
    Rejected,
    Absent,
}

/// Validate one candidate proxy URL, appending the exact operator-facing
/// diagnostic when it is rejected.
fn accept_proxy_url(
    candidate: Option<(String, String)>,
    diagnostics: &mut Vec<ProxyDiagnostic>,
) -> ProxyCandidate {
    let Some((value, name)) = candidate else {
        return ProxyCandidate::Absent;
    };
    let Ok(parsed) = Url::parse(&value) else {
        diagnostics.push(ProxyDiagnostic {
            kind: ProxyDiagnosticKind::Invalid,
            origin: name.clone(),
            message: format!("{name} is not a valid URL; connecting directly"),
        });
        return ProxyCandidate::Rejected;
    };
    let protocol = format!("{}:", parsed.scheme());
    if matches!(
        protocol.as_str(),
        "socks:" | "socks4:" | "socks4a:" | "socks5:" | "socks5h:"
    ) {
        diagnostics.push(ProxyDiagnostic {
            kind: ProxyDiagnosticKind::Socks,
            origin: name.clone(),
            message: format!(
                "{name} names a SOCKS proxy, which is not supported; connecting directly for that scheme — set an http:// or https:// proxy URL instead"
            ),
        });
        return ProxyCandidate::Rejected;
    }
    if !matches!(protocol.as_str(), "http:" | "https:") {
        diagnostics.push(ProxyDiagnostic {
            kind: ProxyDiagnosticKind::Invalid,
            origin: name.clone(),
            message: format!(
                "{name} uses the unsupported {protocol}// scheme; connecting directly for that scheme — set an http:// or https:// proxy URL instead"
            ),
        });
        return ProxyCandidate::Rejected;
    }
    ProxyCandidate::Accepted(value)
}

/// Whether a proxy URL is one this package accepts: parseable, with an
/// `http:` or `https:` scheme.
pub fn is_supported_proxy_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// Resolve one scheme's proxy from its own slot, then the fallbacks — but
/// only when the scheme's own slot was empty.
fn resolve_scheme(own: ProxyCandidate, fallbacks: &[Option<String>]) -> Option<String> {
    match own {
        ProxyCandidate::Accepted(value) => Some(value),
        ProxyCandidate::Rejected => None,
        ProxyCandidate::Absent => fallbacks.iter().flatten().next().cloned(),
    }
}

/// Merge loopback entries into a bypass list, preserving the caller's entries
/// and order. A list of `*` already bypasses everything and is unchanged.
fn with_loopback(no_proxy: Option<&str>) -> String {
    let entries: Vec<&str> = no_proxy
        .unwrap_or("")
        .split(|ch: char| ch == ',' || is_js_whitespace(ch))
        .map(trim_js)
        .filter(|entry| !entry.is_empty())
        .collect();
    if entries.contains(&"*") {
        return "*".to_string();
    }
    let present: Vec<String> = entries.iter().map(|entry| entry.to_lowercase()).collect();
    let mut merged: Vec<String> = entries.iter().map(|entry| (*entry).to_string()).collect();
    for entry in LOOPBACK_NO_PROXY {
        if !present.iter().any(|present| present == entry) {
            merged.push(entry.to_string());
        }
    }
    merged.join(",")
}

/// Split one bypass entry into host and optional port. Bare IPv6 literals do
/// not split on their many colons; bracketed literals split only after `]`.
fn split_host_port(entry: &str) -> (&str, Option<&str>) {
    if let Some(rest) = entry.strip_prefix('[') {
        if let Some(close) = rest.find(']') {
            let host = &rest[..close];
            let after = &rest[close + 1..];
            if let Some(port) = after.strip_prefix(':') {
                return (host, Some(port));
            }
            return (host, None);
        }
    }
    if let Some(colon) = entry.find(':') {
        if entry[colon + 1..].find(':').is_none() {
            return (&entry[..colon], Some(&entry[colon + 1..]));
        }
    }
    (entry, None)
}

/// Whether one dotted-quad component matches the TypeScript octet grammar.
fn valid_ipv4_octet(text: &str) -> bool {
    if text.is_empty() || (text.len() > 1 && text.starts_with('0')) || text.len() > 3 {
        return false;
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    text.parse::<u16>().is_ok_and(|value| value <= 255)
}

/// The whole `127.0.0.0/8` block, not just its first address.
fn is_loopback_ipv4(host: &str) -> bool {
    let Some(rest) = host.strip_prefix("127.") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| valid_ipv4_octet(part))
}

fn strip_edge_brackets_and_dot(hostname: &str) -> String {
    let mut host = hostname;
    if let Some(stripped) = host.strip_prefix('[') {
        host = stripped;
    }
    if let Some(stripped) = host.strip_suffix(']') {
        host = stripped;
    }
    if let Some(stripped) = host.strip_suffix('.') {
        host = stripped;
    }
    host.to_lowercase()
}

fn is_hex_group(text: &str) -> bool {
    !text.is_empty() && text.len() <= 4 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether a host names this machine: loopback or the unspecified address,
/// including IPv4-mapped IPv6 spellings.
pub fn is_loopback_host(hostname: &str) -> bool {
    let host = strip_edge_brackets_and_dot(hostname);
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    if host == "::1" || host == "::" || host == "0.0.0.0" {
        return true;
    }
    if let Some(mapped) = host.strip_prefix("::ffff:") {
        let groups: Vec<&str> = mapped.split(':').collect();
        if groups.len() == 2 && groups.iter().all(|group| is_hex_group(group)) {
            if let Ok(high) = u32::from_str_radix(groups[0], 16) {
                return high >> 8 == 127;
            }
        }
    }
    is_loopback_ipv4(host.strip_prefix("::ffff:").unwrap_or(&host))
}

/// Decide whether a bypass list exempts one URL. Entries match exact hosts
/// and subdomains, accept leading `.` or `*.`, may carry a port, and `*`
/// bypasses everything. CIDR notation deliberately does not match.
pub fn bypasses_proxy(no_proxy: &str, url: &Url) -> bool {
    let host = strip_edge_brackets_and_dot(url.host_str().unwrap_or_default());
    let port = url.port().map_or_else(
        || {
            if url.scheme() == "https:" || url.scheme() == "https" {
                "443".to_string()
            } else {
                "80".to_string()
            }
        },
        |port| port.to_string(),
    );
    for raw in no_proxy.split(|ch: char| ch == ',' || is_js_whitespace(ch)) {
        let entry = trim_js(raw).to_lowercase();
        if entry.is_empty() {
            continue;
        }
        if entry == "*" {
            return true;
        }
        let (entry_host, entry_port) = split_host_port(&entry);
        if let Some(entry_port) = entry_port {
            if entry_port != port {
                continue;
            }
        }
        let mut candidate = entry_host;
        if let Some(stripped) = candidate.strip_prefix("*.") {
            candidate = stripped;
        } else if let Some(stripped) = candidate.strip_prefix('.') {
            candidate = stripped;
        }
        if let Some(stripped) = candidate.strip_suffix('.') {
            candidate = stripped;
        }
        if candidate.is_empty() {
            continue;
        }
        if host == candidate || host.ends_with(&format!(".{candidate}")) {
            return true;
        }
    }
    false
}

/// Resolve the outbound proxy policy for this process.
///
/// A scheme's own variable wins, then `ALL_PROXY`, then — for HTTPS only —
/// the HTTP proxy. A rejected own slot blocks every fallback for that scheme.
pub fn resolve_proxy_policy<E: EnvLookup + ?Sized>(env: &E) -> ProxyResolution {
    let mut diagnostics = Vec::new();
    let all = accept_proxy_url(read_env(env, "all_proxy"), &mut diagnostics);
    let all_value = match all {
        ProxyCandidate::Accepted(value) => Some(value),
        _ => None,
    };
    let env_http = accept_proxy_url(read_env(env, "http_proxy"), &mut diagnostics);
    let env_https = accept_proxy_url(read_env(env, "https_proxy"), &mut diagnostics);
    let http_proxy = resolve_scheme(env_http, &[all_value.clone()]);
    let https_proxy = resolve_scheme(env_https, &[all_value, http_proxy.clone()]);
    if http_proxy.is_none() && https_proxy.is_none() {
        return ProxyResolution {
            policy: DIRECT_POLICY,
            diagnostics,
        };
    }
    ProxyResolution {
        policy: ProxyPolicy {
            http_proxy,
            https_proxy,
            no_proxy: with_loopback(read_env(env, "no_proxy").map(|(value, _)| value).as_deref()),
            source: ProxySource::Env,
        },
        diagnostics,
    }
}

/// Resolve which proxy one URL goes through under a policy.
pub fn proxy_for_url(policy: &ProxyPolicy, url: &Url) -> Option<String> {
    let proxy = match url.scheme() {
        "https" => policy.https_proxy.as_ref(),
        "http" => policy.http_proxy.as_ref(),
        _ => None,
    }?;
    if is_loopback_host(url.host_str().unwrap_or_default()) {
        return None;
    }
    if bypasses_proxy(&policy.no_proxy, url) {
        None
    } else {
        Some(proxy.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROXY: &str = "http://127.0.0.1:7897";
    const OTHER: &str = "http://127.0.0.1:8080";

    fn env(values: &[(&str, &str)]) -> HashMap<String, String> {
        values
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect()
    }

    fn url(value: &str) -> Url {
        Url::parse(value).expect("test URL")
    }

    fn proxied_policy() -> ProxyPolicy {
        ProxyPolicy {
            http_proxy: Some(PROXY.to_string()),
            https_proxy: Some(PROXY.to_string()),
            no_proxy: String::new(),
            source: ProxySource::Env,
        }
    }

    #[test]
    fn loopback_never_routes_through_a_proxy() {
        let policy = proxied_policy();
        for host in [
            "127.0.0.1",
            "127.0.0.2",
            "127.0.0.53",
            "127.255.255.254",
            "localhost",
            "app.localhost",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "0.0.0.0",
        ] {
            let target = url(&format!("http://{host}:8080/"));
            assert_eq!(proxy_for_url(&policy, &target), None, "{host}");
        }
        for host in [
            "128.0.0.1",
            "10.0.0.5",
            "[::ffff:10.0.0.1]",
            "notlocalhost",
            "example.com",
        ] {
            let target = url(&format!("http://{host}:8080/"));
            assert_eq!(
                proxy_for_url(&policy, &target).as_deref(),
                Some(PROXY),
                "{host}"
            );
        }
    }

    #[test]
    fn loopback_rejects_out_of_range_octets_and_reads_mapped_spellings() {
        assert!(!is_loopback_host("127.999.1.1"));
        assert!(!is_loopback_host("1270.0.0.1"));
        assert!(is_loopback_host("::ffff:127.0.0.1"));
        assert!(is_loopback_host("::ffff:7f00:1"));
        assert!(!is_loopback_host("::ffff:10.0.0.1"));
        assert!(!is_loopback_host("::ffff:a00:1"));
    }

    #[test]
    fn resolves_nothing_without_proxy_variables() {
        let resolution = resolve_proxy_policy(&env(&[]));
        assert_eq!(resolution.policy, DIRECT_POLICY);
        assert!(resolution.diagnostics.is_empty());
    }

    #[test]
    fn resolves_schemes_and_merges_loopback_bypasses() {
        let resolution = resolve_proxy_policy(&env(&[
            ("HTTP_PROXY", PROXY),
            ("HTTPS_PROXY", OTHER),
            ("NO_PROXY", "example.com"),
        ]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
        assert_eq!(resolution.policy.https_proxy.as_deref(), Some(OTHER));
        assert_eq!(
            resolution.policy.no_proxy,
            "example.com,localhost,127.0.0.1,::1,[::1]"
        );
        assert_eq!(resolution.policy.source, ProxySource::Env);
    }

    #[test]
    fn lowercase_wins_and_blank_values_do_not_shadow_uppercase() {
        let resolution =
            resolve_proxy_policy(&env(&[("http_proxy", PROXY), ("HTTP_PROXY", OTHER)]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));

        let resolution =
            resolve_proxy_policy(&env(&[("http_proxy", "   "), ("HTTP_PROXY", PROXY)]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
    }

    #[test]
    fn fallback_direction_matches_the_source_contract() {
        let resolution = resolve_proxy_policy(&env(&[("HTTPS_PROXY", PROXY)]));
        assert_eq!(resolution.policy.http_proxy, None);
        assert_eq!(resolution.policy.https_proxy.as_deref(), Some(PROXY));
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("http://example.com/")),
            None
        );
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("https://example.com/")).as_deref(),
            Some(PROXY)
        );

        let resolution = resolve_proxy_policy(&env(&[("HTTP_PROXY", PROXY)]));
        assert_eq!(resolution.policy.https_proxy.as_deref(), Some(PROXY));
    }

    #[test]
    fn all_proxy_backs_both_schemes_but_loses_to_scheme_specific_values() {
        let resolution = resolve_proxy_policy(&env(&[("ALL_PROXY", PROXY)]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
        assert_eq!(resolution.policy.https_proxy.as_deref(), Some(PROXY));

        let resolution =
            resolve_proxy_policy(&env(&[("ALL_PROXY", PROXY), ("HTTPS_PROXY", OTHER)]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
        assert_eq!(resolution.policy.https_proxy.as_deref(), Some(OTHER));
    }

    #[test]
    fn bypass_merging_preserves_star_and_deduplicates_loopback() {
        let resolution = resolve_proxy_policy(&env(&[("HTTP_PROXY", PROXY), ("NO_PROXY", "*")]));
        assert_eq!(resolution.policy.no_proxy, "*");

        let resolution = resolve_proxy_policy(&env(&[
            ("HTTP_PROXY", PROXY),
            ("NO_PROXY", "localhost, 127.0.0.1"),
        ]));
        assert_eq!(resolution.policy.no_proxy, "localhost,127.0.0.1,::1,[::1]");
    }

    #[test]
    fn rejected_own_slots_block_fallbacks() {
        let resolution = resolve_proxy_policy(&env(&[
            ("HTTPS_PROXY", "socks5://127.0.0.1:1080"),
            ("HTTP_PROXY", PROXY),
        ]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
        assert_eq!(resolution.policy.https_proxy, None);
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("https://example.com/")),
            None
        );
        assert!(
            resolution.diagnostics[0]
                .message
                .contains("connecting directly for that scheme")
        );

        let resolution =
            resolve_proxy_policy(&env(&[("HTTPS_PROXY", "not a url"), ("ALL_PROXY", PROXY)]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
        assert_eq!(resolution.policy.https_proxy, None);
    }

    #[test]
    fn diagnostics_have_exact_kinds_origins_and_credential_free_messages() {
        let resolution = resolve_proxy_policy(&env(&[("HTTP_PROXY", "socks5://127.0.0.1:7890")]));
        assert_eq!(resolution.policy, DIRECT_POLICY);
        assert_eq!(resolution.diagnostics.len(), 1);
        assert_eq!(resolution.diagnostics[0].kind, ProxyDiagnosticKind::Socks);
        assert_eq!(resolution.diagnostics[0].origin, "HTTP_PROXY");
        assert!(
            resolution.diagnostics[0]
                .message
                .contains("SOCKS proxy, which is not supported")
        );
        assert!(!resolution.diagnostics[0].message.contains("7890"));

        let resolution = resolve_proxy_policy(&env(&[("HTTP_PROXY", "not a url")]));
        assert_eq!(resolution.diagnostics[0].kind, ProxyDiagnosticKind::Invalid);
        assert_eq!(
            resolution.diagnostics[0].message,
            "HTTP_PROXY is not a valid URL; connecting directly"
        );

        let resolution = resolve_proxy_policy(&env(&[("HTTP_PROXY", "ftp://proxy.example")]));
        assert!(
            resolution.diagnostics[0]
                .message
                .contains("unsupported ftp:// scheme")
        );
    }

    #[test]
    fn bypass_matching_matches_documented_vocabulary() {
        let cases: &[(&str, &str, bool)] = &[
            ("example.com", "http://example.com/a", true),
            ("example.com", "http://sub.example.com/a", true),
            ("example.com", "http://notexample.com/a", false),
            (".example.com", "http://sub.example.com/a", true),
            ("*.example.com", "http://sub.example.com/a", true),
            ("example.com", "http://example.com./a", true),
            ("*", "http://anything.example/a", true),
            ("example.com:8080", "http://example.com:8080/a", true),
            ("example.com:8080", "http://example.com:9090/a", false),
            ("example.com:80", "http://example.com/a", true),
            ("example.com:443", "https://example.com/a", true),
            ("EXAMPLE.com", "http://example.COM/a", true),
            ("localhost", "http://localhost:3000/a", true),
            ("127.0.0.1", "http://127.0.0.1:7777/a", true),
        ];
        for (no_proxy, target, expected) in cases {
            assert_eq!(
                bypasses_proxy(no_proxy, &url(target)),
                *expected,
                "{no_proxy} {target}"
            );
        }
        assert!(bypasses_proxy("::1", &url("http://[::1]:3000/a")));
        assert!(bypasses_proxy("[::1]", &url("http://[::1]/a")));
        assert!(bypasses_proxy("[::1]:3000", &url("http://[::1]:3000/a")));
        assert!(!bypasses_proxy("[::1]:3000", &url("http://[::1]:4000/a")));
        assert!(!bypasses_proxy("10.0.0.0/8", &url("http://10.1.2.3/a")));
        assert!(!bypasses_proxy(" , , [ , .", &url("http://example.com/a")));
    }

    #[test]
    fn proxy_for_url_selects_scheme_bypass_loopback_and_direct_policy() {
        let resolution = resolve_proxy_policy(&env(&[
            ("HTTP_PROXY", PROXY),
            ("HTTPS_PROXY", OTHER),
            ("NO_PROXY", "direct.example"),
        ]));
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("http://example.com/")).as_deref(),
            Some(PROXY)
        );
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("https://example.com/")).as_deref(),
            Some(OTHER)
        );
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("https://direct.example/")),
            None
        );
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("http://127.0.0.1:9000/")),
            None
        );
        assert_eq!(
            proxy_for_url(&resolution.policy, &url("ws://example.com/")),
            None
        );
        assert_eq!(
            proxy_for_url(&DIRECT_POLICY, &url("https://example.com/")),
            None
        );
    }

    #[test]
    fn whitespace_handling_follows_the_ecmascript_set() {
        // U+FEFF is ECMAScript whitespace and therefore blank after trimming;
        // U+0085 is Unicode White_Space but not ECMAScript whitespace, so it
        // neither trims nor separates a bypass entry in the source grammar.
        let resolution =
            resolve_proxy_policy(&env(&[("http_proxy", "\u{feff}"), ("HTTP_PROXY", PROXY)]));
        assert_eq!(resolution.policy.http_proxy.as_deref(), Some(PROXY));
        assert!(!bypasses_proxy(
            "example.com\u{0085}",
            &url("http://example.com/")
        ));
        assert!(bypasses_proxy(
            "example.com\u{feff}",
            &url("http://example.com/")
        ));
    }

    #[test]
    fn serde_uses_the_typescript_field_spellings_and_omits_absent_slots() {
        let value = dsh_prelude::serde_json::to_value(proxied_policy()).expect("serialize");
        assert_eq!(value["httpProxy"], PROXY);
        assert_eq!(value["httpsProxy"], PROXY);
        assert_eq!(value["noProxy"], "");
        assert_eq!(value["source"], "env");

        let direct = dsh_prelude::serde_json::to_value(DIRECT_POLICY).expect("serialize");
        assert!(direct.get("httpProxy").is_none());
        assert!(direct.get("httpsProxy").is_none());
        assert_eq!(direct["source"], "none");
    }
}
