//! Child environment scrubbing and proxy overlay application.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::sync::{LazyLock, RwLock};

use regex::Regex;

use super::DSH_ENV_PREFIX;

/// The oracle's credential-shaped environment matcher,
/// `/KEY|PASSWORD|SECRET|TOKEN/i`, including Unicode-aware case-insensitive matching.
pub static SENSITIVE_ENV_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?i:KEY|PASSWORD|SECRET|TOKEN)").expect("static regex is valid"));

/// Whether an environment name is credential-shaped under the oracle regex.
pub fn sensitive_env_name(key: &str) -> bool {
    SENSITIVE_ENV_PATTERN.is_match(key)
}

fn retain_ambient(key: &OsStr) -> bool {
    let key = key.to_string_lossy();
    !key.to_uppercase().starts_with(DSH_ENV_PREFIX) && !sensitive_env_name(&key)
}

/// Proxy facts needed to reconstruct `proxyEnvironmentForChild()`.
///
/// This is the narrow cross-lane facade for the Rust HTTP-proxy installer:
/// when it installs an environment-sourced policy, it publishes the resolved
/// policy fields plus the six user-inherited `http(s)_proxy`/`no_proxy` names
/// here; when it disposes to no active policy it publishes `None`. Keeping the
/// original inherited spelling is essential: a value the user set for another
/// tool (for example a SOCKS proxy used by curl) is restored rather than
/// replaced by this process's normalized routing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxyChildEnvironmentFacts {
    /// Resolved validated proxy for `http:` origins.
    pub http_proxy: Option<String>,
    /// Resolved validated proxy for `https:` origins.
    pub https_proxy: Option<String>,
    /// Effective bypass list, already merged with loopback entries.
    pub no_proxy: String,
    /// User-exported values for the six HTTP/HTTPS/NO_PROXY names. Absence means undefined.
    pub inherited: BTreeMap<String, String>,
}

static ACTIVE_PROXY_CHILD_FACTS: RwLock<Option<ProxyChildEnvironmentFacts>> = RwLock::new(None);

/// Publish or clear the process-wide proxy facts used by [`scrubbed_parent_env`].
///
/// Integration ownership: only the HTTP-proxy installation lane may call this,
/// in the same commit/dispose order as its transport installation. This facade
/// exists because the subprocess service definition must not own proxy policy
/// resolution itself.
pub fn publish_proxy_child_environment_facts(facts: Option<ProxyChildEnvironmentFacts>) {
    *ACTIVE_PROXY_CHILD_FACTS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = facts;
}

const HTTP_PROXY_NAMES: [&str; 2] = ["http_proxy", "HTTP_PROXY"];
const HTTPS_PROXY_NAMES: [&str; 2] = ["https_proxy", "HTTPS_PROXY"];
const NO_PROXY_NAMES: [&str; 2] = ["no_proxy", "NO_PROXY"];

fn supported_proxy_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
}

/// Build the oracle's `proxyEnvironmentForChild()` overlay for active facts.
///
/// Values are `Option<String>` because the overlay is an environment diff:
/// `Some` writes a name and `None` removes it. An empty map means no proxy is
/// active.
pub fn proxy_environment_overlay(
    facts: &ProxyChildEnvironmentFacts,
) -> BTreeMap<String, Option<String>> {
    let mut overlay = BTreeMap::new();
    overlay.insert("NODE_USE_ENV_PROXY".to_string(), Some("1".to_string()));

    for (names, resolved, honor_inherited) in [
        (HTTP_PROXY_NAMES.as_slice(), facts.http_proxy.clone(), true),
        (
            HTTPS_PROXY_NAMES.as_slice(),
            facts.https_proxy.clone(),
            true,
        ),
        (
            NO_PROXY_NAMES.as_slice(),
            Some(facts.no_proxy.clone()),
            false,
        ),
    ] {
        // Naming a scheme in either casing claims that scheme: the child then
        // gets exactly what the user wrote, in the casing they wrote it.
        let named = honor_inherited && names.iter().any(|name| facts.inherited.contains_key(*name));
        for name in names {
            let value = if named {
                facts.inherited.get(*name).cloned()
            } else {
                resolved.clone()
            };
            overlay.insert((*name).to_string(), value);
        }
    }

    let parsed_by_node = HTTP_PROXY_NAMES
        .into_iter()
        .chain(HTTPS_PROXY_NAMES)
        .collect::<Vec<_>>();
    if parsed_by_node.iter().any(|name| {
        overlay
            .get(*name)
            .and_then(Option::as_ref)
            .is_some_and(|value| !supported_proxy_url(value))
    }) {
        // Deleting the overlay entry means an explicitly inherited
        // NODE_USE_ENV_PROXY is left untouched, matching the oracle exactly.
        overlay.remove("NODE_USE_ENV_PROXY");
    }
    overlay
}

fn active_proxy_overlay() -> BTreeMap<String, Option<String>> {
    ACTIVE_PROXY_CHILD_FACTS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(proxy_environment_overlay)
        .unwrap_or_default()
}

/// Merge explicit child environment entries over a scrubbed base.
///
/// `Some` writes an entry and `None` is a tombstone. Explicit entries are a
/// deliberate caller opt-in, so credential-shaped names and current `DSH_*`
/// facts supplied here survive the ambient scrub. On Windows, writes first
/// remove case-insensitive equivalents because environment names fold case.
pub fn merge_child_env(
    mut base: BTreeMap<OsString, OsString>,
    overrides: impl IntoIterator<Item = (OsString, Option<OsString>)>,
) -> BTreeMap<OsString, OsString> {
    for (key, value) in overrides {
        #[cfg(windows)]
        base.retain(|candidate, _| {
            !candidate
                .to_string_lossy()
                .eq_ignore_ascii_case(&key.to_string_lossy())
        });
        match value {
            Some(value) => {
                base.insert(key, value);
            }
            None => {
                base.remove(&key);
            }
        }
    }
    base
}

/// The ambient parent environment minus credential-shaped names and all
/// `DSH_*` names, with the active proxy child overlay applied.
///
/// Both scrubs match case-insensitively. `PATH`, `HOME`, locale, and ordinary
/// proxy variables survive; harness identity and credentials never leak
/// implicitly. When the proxy integration has published active facts, the
/// overlay restores user-exported proxy spellings or fills resolved names a
/// child runtime needs to follow the same route as its parent.
pub fn scrubbed_parent_env() -> BTreeMap<OsString, OsString> {
    let env = std::env::vars_os()
        .filter(|(key, _)| retain_ambient(key))
        .collect();
    merge_child_env(
        env,
        active_proxy_overlay()
            .into_iter()
            .map(|(key, value)| (OsString::from(key), value.map(OsString::from))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(
        inherited: &[(&str, &str)],
        http_proxy: Option<&str>,
        https_proxy: Option<&str>,
    ) -> ProxyChildEnvironmentFacts {
        ProxyChildEnvironmentFacts {
            http_proxy: http_proxy.map(str::to_string),
            https_proxy: https_proxy.map(str::to_string),
            no_proxy: "localhost,127.0.0.1,::1,[::1]".to_string(),
            inherited: inherited
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        }
    }

    #[test]
    fn inherited_keys_are_scrubbed_case_insensitively_and_explicit_overrides_are_preserved() {
        for key in ["myKey", "password", "old_secret", "API_TOKEN", "dsh_tool"] {
            assert!(!retain_ambient(OsStr::new(key)));
        }
        assert!(retain_ambient(OsStr::new("PATH")));
        let env = merge_child_env(
            BTreeMap::from([(OsString::from("PATH"), OsString::from("old"))]),
            [
                (OsString::from("PATH"), None),
                (OsString::from("DSH_TOOL"), Some(OsString::from("current"))),
            ],
        );
        assert_eq!(
            env,
            BTreeMap::from([(OsString::from("DSH_TOOL"), OsString::from("current"))])
        );
        assert!(merge_child_env(BTreeMap::new(), []).is_empty());
    }

    #[test]
    fn proxy_overlay_restores_user_spelling_and_fills_unnamed_scheme() {
        let overlay = proxy_environment_overlay(&facts(
            &[("HTTP_PROXY", "http://proxy:8080")],
            Some("http://proxy:8080"),
            Some("http://proxy:8080"),
        ));
        assert_eq!(
            overlay.get("NODE_USE_ENV_PROXY").and_then(Option::as_deref),
            Some("1")
        );
        assert_eq!(overlay.get("http_proxy"), Some(&None));
        assert_eq!(
            overlay.get("HTTP_PROXY").and_then(Option::as_deref),
            Some("http://proxy:8080")
        );
        assert_eq!(
            overlay.get("https_proxy").and_then(Option::as_deref),
            Some("http://proxy:8080")
        );
        assert_eq!(
            overlay.get("HTTPS_PROXY").and_then(Option::as_deref),
            Some("http://proxy:8080")
        );
        assert_eq!(
            overlay.get("NO_PROXY").and_then(Option::as_deref),
            Some("localhost,127.0.0.1,::1,[::1]")
        );
    }

    #[test]
    fn proxy_overlay_keeps_unsupported_user_value_and_withholds_node_flag() {
        let overlay = proxy_environment_overlay(&facts(
            &[
                ("HTTP_PROXY", "http://proxy:8080"),
                ("https_proxy", "socks5://127.0.0.1:1080"),
            ],
            Some("http://proxy:8080"),
            None,
        ));
        assert!(!overlay.contains_key("NODE_USE_ENV_PROXY"));
        assert_eq!(
            overlay.get("https_proxy").and_then(Option::as_deref),
            Some("socks5://127.0.0.1:1080")
        );
        assert_eq!(overlay.get("HTTPS_PROXY"), Some(&None));
        assert_eq!(
            overlay.get("NO_PROXY").and_then(Option::as_deref),
            Some("localhost,127.0.0.1,::1,[::1]")
        );
    }

    #[test]
    fn absent_scheme_is_removed_when_the_user_never_named_it() {
        let overlay = proxy_environment_overlay(&facts(
            &[("HTTP_PROXY", "http://proxy:8080")],
            Some("http://proxy:8080"),
            None,
        ));
        assert_eq!(overlay.get("https_proxy"), Some(&None));
        assert_eq!(overlay.get("HTTPS_PROXY"), Some(&None));
    }
}
