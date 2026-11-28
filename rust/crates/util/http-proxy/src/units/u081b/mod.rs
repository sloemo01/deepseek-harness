//! Outbound HTTP proxy route policy resolved once from launch environment.

use std::collections::HashMap;
use std::env;

/// How one request must be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyRoute {
    /// Connect directly, either because no proxy matches or `NO_PROXY` bypasses it.
    Direct,
    /// Connect through this absolute HTTP/HTTPS proxy URL.
    Proxy(String),
}

/// Proxy policy resolved from explicit environment variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyPolicy {
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub no_proxy: Vec<String>,
}

impl ProxyPolicy {
    pub fn from_map(env: &HashMap<String, String>) -> Self {
        fn lookup(env: &HashMap<String, String>, lower: &str, upper: &str) -> Option<String> {
            // Unix process lookup convention: lowercase wins when both forms are present.
            env.get(lower)
                .or_else(|| env.get(upper))
                .filter(|value| !value.trim().is_empty())
                .cloned()
        }
        Self {
            http_proxy: lookup(env, "http_proxy", "HTTP_PROXY"),
            https_proxy: lookup(env, "https_proxy", "HTTPS_PROXY"),
            no_proxy: lookup(env, "no_proxy", "NO_PROXY")
                .map(|value| {
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|item| !item.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub fn from_process() -> Self {
        Self::from_map(&env::vars().collect())
    }

    fn host_of(url: &str) -> Option<String> {
        let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
        let authority = rest.split('/').next()?;
        let host = authority.rsplit('@').next()?.split(':').next()?;
        (!host.is_empty()).then(|| {
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .to_ascii_lowercase()
        })
    }

    fn bypassed(&self, host: &str) -> bool {
        self.no_proxy.iter().any(|entry| {
            let entry = entry.trim().to_ascii_lowercase();
            entry == "*"
                || host == entry.trim_start_matches('.')
                || (entry.starts_with('.') && host.ends_with(&entry))
                || (!entry.starts_with('.') && host.ends_with(&format!(".{entry}")))
        })
    }

    /// Decide the route of one absolute URL. Malformed input is direct rather
    /// than silently routing through an unrelated proxy.
    pub fn route_for(&self, url: &str) -> ProxyRoute {
        let Some(host) = Self::host_of(url) else {
            return ProxyRoute::Direct;
        };
        if self.bypassed(&host) {
            return ProxyRoute::Direct;
        }
        let lower = url.to_ascii_lowercase();
        let proxy = if lower.starts_with("https:") {
            self.https_proxy.as_ref().or(self.http_proxy.as_ref())
        } else {
            self.http_proxy.as_ref()
        };
        proxy.cloned().map_or(ProxyRoute::Direct, ProxyRoute::Proxy)
    }
}

/// Ask how one request is sent under process environment policy.
pub fn proxy_route_for(url: &str) -> ProxyRoute {
    ProxyPolicy::from_process().route_for(url)
}

/// Strip ambient proxy variables for deterministic replay.
pub fn cleared_proxy_env(env: &mut HashMap<String, String>) {
    for key in [
        "http_proxy",
        "HTTP_PROXY",
        "https_proxy",
        "HTTPS_PROXY",
        "no_proxy",
        "NO_PROXY",
    ] {
        env.remove(key);
    }
}

/// Build the proxy environment a child sees. `NO_PROXY` localhost entries are
/// retained; absent values inherit the parent's effective forms exactly.
pub fn proxy_environment_for_child(env: &HashMap<String, String>) -> HashMap<String, String> {
    let policy = ProxyPolicy::from_map(env);
    let mut child = HashMap::new();
    if let Some(value) = policy.http_proxy {
        child.insert("http_proxy".to_string(), value);
    }
    if let Some(value) = policy.https_proxy {
        child.insert("https_proxy".to_string(), value);
    }
    if !policy.no_proxy.is_empty() {
        child.insert("no_proxy".to_string(), policy.no_proxy.join(","));
    }
    child
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_proxy_supports_exact_suffix_wildcard() {
        let env = HashMap::from([
            ("https_proxy".to_string(), "http://proxy:8080".to_string()),
            (
                "no_proxy".to_string(),
                "example.com,.internal,localhost".to_string(),
            ),
        ]);
        let policy = ProxyPolicy::from_map(&env);
        assert_eq!(
            policy.route_for("https://api.example.com/x"),
            ProxyRoute::Direct
        );
        assert_eq!(policy.route_for("https://a.internal/x"), ProxyRoute::Direct);
        assert_eq!(
            policy.route_for("https://other.test/x"),
            ProxyRoute::Proxy("http://proxy:8080".to_string())
        );
    }

    #[test]
    fn lowercase_wins_and_clears_both_cases() {
        let mut env = HashMap::from([
            ("HTTP_PROXY".to_string(), "upper".to_string()),
            ("http_proxy".to_string(), "lower".to_string()),
        ]);
        assert_eq!(
            ProxyPolicy::from_map(&env).http_proxy.as_deref(),
            Some("lower")
        );
        cleared_proxy_env(&mut env);
        assert!(env.is_empty());
    }
}
