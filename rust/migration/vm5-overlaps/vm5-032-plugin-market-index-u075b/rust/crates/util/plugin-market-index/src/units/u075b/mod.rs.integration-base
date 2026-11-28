//! Plugin market index format 1: validated records, Git source addresses, and install targets.

use std::collections::{HashMap, HashSet};

use dsh_util_package_manifest::units::u079b::LocalizedText;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketDeclaration {
    pub title: LocalizedText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarketSortOrder {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketSortKeyDeclaration {
    pub title: LocalizedText,
    pub order: MarketSortOrder,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MarketIndexMetadata {
    pub categories: HashMap<String, MarketDeclaration>,
    pub labels: HashMap<String, MarketDeclaration>,
    pub sort_keys: HashMap<String, MarketSortKeyDeclaration>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MarketPluginMetadata {
    pub category: Option<String>,
    pub keywords: Vec<String>,
    pub labels: Vec<String>,
    pub sort_keys: HashMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketRepository {
    /// Absolute http(s) repository web URL without credentials, query, or fragment.
    pub url: String,
    /// Relative POSIX package directory; absent means the repository root.
    pub directory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum MarketSource {
    Npm {
        registry: Option<String>,
    },
    Git {
        /// Canonical https repository URL without credentials, query, or fragment.
        url: String,
        /// Lowercase 40-hex-digit commit SHA.
        commit: String,
        path: Option<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketEngines {
    /// SemVer range of compatible DSH versions; absent means any DSH version.
    pub dsh: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketVersion {
    pub version: String,
    pub publish_timestamp: u64,
    pub source: MarketSource,
    #[serde(default)]
    pub engines: MarketEngines,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketPlugin {
    pub name: String,
    pub title: Option<LocalizedText>,
    pub description: Option<LocalizedText>,
    pub icon: Option<String>,
    pub author: Option<String>,
    pub homepage: Option<String>,
    pub repository: Option<MarketRepository>,
    #[serde(default)]
    pub metadata: MarketPluginMetadata,
    /// Non-empty, in descending SemVer precedence.
    pub versions: Vec<MarketVersion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketIndex {
    pub format: u32,
    pub title: LocalizedText,
    pub description: Option<LocalizedText>,
    #[serde(default)]
    pub metadata: MarketIndexMetadata,
    pub plugins: Vec<MarketPlugin>,
}

/// Arguments that install one exact version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketInstallTarget {
    /// Install spec accepted by the package manager.
    pub spec: String,
    /// Registry to ask first; absent means the installing client's configured registry.
    pub registry: Option<String>,
}

/// An index that violates format 1; `path` is the JSON path of the offending value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketIndexError {
    pub path: String,
    pub reason: String,
}

impl std::fmt::Display for MarketIndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.path, self.reason)
    }
}
impl std::error::Error for MarketIndexError {}

pub const MAX_INLINE_ICON_BYTES: usize = 32 * 1024;
const MAX_PUBLISH_TIMESTAMP: u64 = 100_000_000_000;

fn error(path: impl Into<String>, reason: impl Into<String>) -> MarketIndexError {
    MarketIndexError {
        path: path.into(),
        reason: reason.into(),
    }
}

fn valid_package_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 214
        && name.split('/').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && part.chars().all(|c| {
                    c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || matches!(c, '.' | '_' | '~' | '-' | '@')
                })
        })
        && (!name.starts_with('@') || name.contains('/'))
}

fn valid_exact_semver(version: &str) -> bool {
    let mut parts = version
        .splitn(2, '+')
        .next()
        .unwrap_or("")
        .splitn(2, '-')
        .next()
        .unwrap_or("")
        .split('.');
    matches!((parts.next(), parts.next(), parts.next(), parts.next()), (Some(a), Some(b), Some(c), None)
        if [a,b,c].iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()) && (*part == "0" || !part.starts_with('0'))))
}

fn valid_package_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|segment| {
            segment != "."
                && segment != ".."
                && !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '@' | '+' | '-'))
        })
}

fn valid_http_url(url: &str, https_only: bool, canonical: bool) -> bool {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || (!https_only && lower.starts_with("http://"))) {
        return false;
    }
    if url.contains(['?', '#']) || url.contains('@') || url.chars().any(char::is_whitespace) {
        return false;
    }
    !canonical || lower == url
}

fn inline_icon_valid(icon: &str) -> bool {
    let Some((prefix, payload)) = icon.split_once(";base64,") else {
        return false;
    };
    if !matches!(
        prefix,
        "data:image/svg+xml" | "data:image/png" | "data:image/jpeg" | "data:image/webp"
    ) {
        return false;
    }
    if payload.len() % 4 != 0
        || !payload
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    {
        return false;
    }
    // Exact decoded length without allocating: 3 bytes per quantum, less padding.
    let padding = payload.chars().rev().take_while(|c| *c == '=').count();
    payload.len() / 4 * 3 - padding <= MAX_INLINE_ICON_BYTES
}

fn validate_plugin(
    plugin: &MarketPlugin,
    index: usize,
    metadata: &MarketIndexMetadata,
    names: &mut HashSet<String>,
) -> Result<(), MarketIndexError> {
    let path = format!("$.plugins[{index}]");
    if !valid_package_name(&plugin.name) {
        return Err(error(format!("{path}.name"), "must be an npm package name"));
    }
    if !names.insert(plugin.name.clone()) {
        return Err(error(format!("{path}.name"), "must be unique"));
    }
    if let Some(category) = &plugin.metadata.category {
        if !metadata.categories.contains_key(category) {
            return Err(error(
                format!("{path}.metadata.category"),
                "references an undeclared category",
            ));
        }
    }
    let mut labels = HashSet::new();
    for (position, label) in plugin.metadata.labels.iter().enumerate() {
        if !metadata.labels.contains_key(label) {
            return Err(error(
                format!("{path}.metadata.labels[{position}]"),
                "references an undeclared label",
            ));
        }
        if !labels.insert(label) {
            return Err(error(
                format!("{path}.metadata.labels"),
                "must not repeat a label",
            ));
        }
    }
    for key in plugin.metadata.sort_keys.keys() {
        if !metadata.sort_keys.contains_key(key) {
            return Err(error(
                format!("{path}.metadata.sortKeys.{key}"),
                "references an undeclared sort key",
            ));
        }
    }
    if let Some(icon) = &plugin.icon {
        let absolute = valid_http_url(icon, false, false);
        if !absolute && !inline_icon_valid(icon) {
            return Err(error(
                format!("{path}.icon"),
                "must be an absolute http(s) URL or bounded image data URL",
            ));
        }
    }
    if let Some(repository) = &plugin.repository {
        if !valid_http_url(&repository.url, false, false) {
            return Err(error(
                format!("{path}.repository.url"),
                "must be an absolute http(s) URL without credentials, query, or fragment",
            ));
        }
        if let Some(directory) = &repository.directory {
            if !valid_package_path(directory) {
                return Err(error(
                    format!("{path}.repository.directory"),
                    "must be a relative package directory",
                ));
            }
        }
    }
    if plugin.versions.is_empty() {
        return Err(error(format!("{path}.versions"), "must not be empty"));
    }
    let mut versions = HashSet::new();
    for (position, version) in plugin.versions.iter().enumerate() {
        let at = format!("{path}.versions[{position}]");
        if !valid_exact_semver(&version.version) {
            return Err(error(
                format!("{at}.version"),
                "must be an exact SemVer version",
            ));
        }
        if !versions.insert(version.version.clone()) {
            return Err(error(
                format!("{at}.version"),
                "must be unique within its plugin",
            ));
        }
        if version.publish_timestamp > MAX_PUBLISH_TIMESTAMP {
            return Err(error(
                format!("{at}.publishTimestamp"),
                "must be a Unix timestamp in seconds",
            ));
        }
        match &version.source {
            MarketSource::Npm { registry } => {
                if let Some(registry) = registry {
                    if !valid_http_url(registry, false, false) {
                        return Err(error(
                            format!("{at}.source.registry"),
                            "must be an absolute http(s) URL",
                        ));
                    }
                }
            }
            MarketSource::Git {
                url,
                commit,
                path: package_path,
            } => {
                if !valid_http_url(url, true, false) {
                    return Err(error(
                        format!("{at}.source.url"),
                        "must be a canonical https repository URL",
                    ));
                }
                if commit.len() != 40
                    || !commit
                        .chars()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                {
                    return Err(error(
                        format!("{at}.source.commit"),
                        "must be a lowercase 40-hex-digit commit SHA",
                    ));
                }
                if let Some(package_path) = package_path {
                    if !valid_package_path(package_path) {
                        return Err(error(
                            format!("{at}.source.path"),
                            "must be a relative package directory",
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Validate a decoded format-1 index. Members the format does not define are
/// dropped by serde before this semantic validation.
pub fn validate_market_index(index: &MarketIndex) -> Result<(), MarketIndexError> {
    if index.format != 1 {
        return Err(error("$.format", "must be 1"));
    }
    if let LocalizedText::Translations(map) = &index.title {
        if !map.contains_key("en") {
            return Err(error("$.title", "must contain en"));
        }
    }
    let mut names = HashSet::new();
    for (position, plugin) in index.plugins.iter().enumerate() {
        validate_plugin(plugin, position, &index.metadata, &mut names)?;
    }
    Ok(())
}

/// Parse and validate JSON format 1.
pub fn parse_market_index(text: &str) -> Result<MarketIndex, MarketIndexError> {
    let index: MarketIndex = serde_json::from_str(text)
        .map_err(|parse| error("$", format!("must be a valid market index: {parse}")))?;
    validate_market_index(&index)?;
    Ok(index)
}

/// Select the install arguments of one exact version.
pub fn market_install_target(plugin: &MarketPlugin, version: &str) -> Option<MarketInstallTarget> {
    let version = plugin
        .versions
        .iter()
        .find(|candidate| candidate.version == version)?;
    Some(match &version.source {
        MarketSource::Npm { registry } => MarketInstallTarget {
            spec: format!("{}@{}", plugin.name, version.version),
            registry: registry.clone(),
        },
        MarketSource::Git { url, commit, path } => MarketInstallTarget {
            spec: format!(
                "git+{url}#{commit}{}",
                path.as_ref()
                    .map_or(String::new(), |path| format!("&path:{path}"))
            ),
            registry: None,
        },
    })
}

/// A Git remote and the file it provides to a market index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitMarketIndexSource {
    pub url: String,
    pub repository: String,
    pub path: String,
    pub reference: Option<String>,
}

/// Recognize Git repository addresses without contacting the source.
pub fn is_git_market_index_source_address(input: &str) -> bool {
    let address = input.trim();
    address.starts_with("git+https://")
        || address.starts_with("git+ssh://")
        || address.starts_with("ssh://")
        || (address.starts_with("git@github.com:") && !address.contains(['?', '#']))
        || (address.starts_with("https://github.com/")
            && address.trim_end_matches('/').split('/').count() == 5)
        || (address.starts_with("https://") && address.trim_end_matches('/').ends_with(".git"))
}

fn split_query(input: &str) -> (String, HashMap<String, String>) {
    let Some((base, query)) = input.split_once('?') else {
        return (input.to_string(), HashMap::new());
    };
    let mut options = HashMap::new();
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=') {
            options.insert(key.to_string(), value.to_string());
        }
    }
    (base.to_string(), options)
}

/// Parse a Git index address for use as a source key and Git remote.
pub fn parse_git_market_index_source(input: &str) -> Result<GitMarketIndexSource, String> {
    if !input.starts_with("git+https://") && !input.starts_with("git+ssh://") {
        return Err("Use a git+https or git+ssh index address".to_string());
    }
    if input.contains('#') || input.contains('\\') || input.chars().any(char::is_whitespace) {
        return Err(
            "Git index addresses cannot contain credentials, whitespace, or fragments".to_string(),
        );
    }
    let remote_text = input.replacen("git+", "", 1);
    if remote_text.contains('@') && remote_text.starts_with("https://") {
        return Err("HTTPS Git index addresses cannot contain credentials".to_string());
    }
    let (base, options) = split_query(&remote_text);
    if options.keys().any(|key| key != "path" && key != "ref") {
        return Err("A Git index address accepts one path and one ref option".to_string());
    }
    let path = options
        .get("path")
        .cloned()
        .unwrap_or_else(|| "index.json".to_string());
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
        || path.contains('\\')
    {
        return Err("Use an index file path relative to the repository root".to_string());
    }
    let reference = options.get("ref").map(|value| {
        if value.len() == 40 && value.chars().all(|c| c.is_ascii_hexdigit()) {
            value.to_ascii_lowercase()
        } else {
            value.clone()
        }
    });
    if let Some(reference) = &reference {
        if reference == "@"
            || reference == "HEAD"
            || reference.starts_with('-')
            || reference.contains("..")
            || reference.contains("@{")
            || reference.ends_with('.')
        {
            return Err("Use a Git branch name or a full commit SHA".to_string());
        }
    }
    let without_scheme = base.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    let host_path = without_scheme
        .split_once('/')
        .map(|(_, path)| path)
        .unwrap_or("");
    if host_path.is_empty() {
        return Err("Use a Git repository address with a host and repository path".to_string());
    }
    let mut url = format!("git+{base}");
    let mut params = Vec::new();
    if path != "index.json" {
        params.push(format!("path={path}"));
    }
    if let Some(reference) = &reference {
        params.push(format!("ref={reference}"));
    }
    if !params.is_empty() {
        url.push('?');
        url.push_str(&params.join("&"));
    }
    Ok(GitMarketIndexSource {
        url,
        repository: base,
        path,
        reference,
    })
}

/// Turn a pasted Git repository link into an explicit Git index address.
pub fn git_market_index_source(
    input: &str,
    path: Option<&str>,
    reference: Option<&str>,
) -> Result<String, String> {
    let mut address = input.trim().to_string();
    if let Some(project) = address.strip_prefix("git@github.com:") {
        address = format!("ssh://git@github.com/{project}");
    }
    if address.starts_with("git+") {
        address = address.replacen("git+", "", 1);
    }
    let mut params = Vec::new();
    if let Some(path) = path.filter(|value| !value.is_empty()) {
        params.push(format!("path={path}"));
    }
    if let Some(reference) = reference.filter(|value| !value.is_empty()) {
        params.push(format!("ref={reference}"));
    }
    if !params.is_empty() {
        address.push(if address.contains('?') { '&' } else { '?' });
        address.push_str(&params.join("&"));
    }
    parse_git_market_index_source(&format!("git+{address}")).map(|source| source.url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_and_package_path_rules_are_strict() {
        assert!(valid_exact_semver("1.2.3-rc.1+build"));
        assert!(!valid_exact_semver("1.02.3"));
        assert!(valid_package_path("packages/a-b_c.d"));
        assert!(!valid_package_path("../x"));
    }

    #[test]
    fn git_source_parsing_defaults_index_path() {
        let source = parse_git_market_index_source("git+https://github.com/example/repo").unwrap();
        assert_eq!(source.path, "index.json");
        assert_eq!(source.url, "git+https://github.com/example/repo");
        assert!(is_git_market_index_source_address(
            "git@github.com:example/repo"
        ));
    }
}
