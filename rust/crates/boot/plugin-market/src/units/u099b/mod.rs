//! Plugin-market index validation, querying, detail selection, and source policy.

use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use unicode_normalization::UnicodeNormalization;
use url::Url;

pub type LocalizedText = Value;
pub type PluginDetailDocumentId = String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDeclaration {
    pub title: LocalizedText,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSortKeyDeclaration {
    pub title: LocalizedText,
    pub order: SortDirection,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketIndexMetadata {
    #[serde(default)]
    pub categories: BTreeMap<String, MarketDeclaration>,
    #[serde(default)]
    pub labels: BTreeMap<String, MarketDeclaration>,
    #[serde(default)]
    pub sort_keys: BTreeMap<String, MarketSortKeyDeclaration>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketPluginMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub sort_keys: BTreeMap<String, f64>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketRepository {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum MarketSource {
    Npm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<String>,
    },
    Git {
        url: String,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketEngines {
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
#[serde(rename_all = "camelCase")]
pub struct MarketPlugin {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<MarketRepository>,
    #[serde(default)]
    pub metadata: MarketPluginMetadata,
    pub versions: Vec<MarketVersion>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketIndex {
    pub format: u8,
    pub title: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default)]
    pub metadata: MarketIndexMetadata,
    pub plugins: Vec<MarketPlugin>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexParseFailure {
    pub path: String,
    pub reason: String,
    pub message: String,
}
#[derive(Debug, Clone, PartialEq)]
pub enum IndexParseResult {
    Ok(MarketIndex),
    Err(IndexParseFailure),
}

fn fail(path: &str, reason: impl Into<String>) -> IndexParseResult {
    let reason = reason.into();
    IndexParseResult::Err(IndexParseFailure {
        path: path.into(),
        reason: reason.clone(),
        message: reason,
    })
}
fn localized_valid(value: &LocalizedText) -> bool {
    value.as_str().is_some()
        || value
            .as_object()
            .is_some_and(|v| !v.is_empty() && v.values().all(|v| v.as_str().is_some()))
}
fn valid_posix_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
}
fn valid_url(text: &str, credentials: bool) -> bool {
    Url::parse(text).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.fragment().is_none()
            && (credentials || (url.username().is_empty() && url.password().is_none()))
    })
}

fn validate_index(
    mut index: MarketIndex,
    base_url: &str,
) -> Result<MarketIndex, IndexParseFailure> {
    if index.format != 1 {
        return Err(IndexParseFailure {
            path: "$.format".into(),
            reason: "must be 1".into(),
            message: "format must be 1".into(),
        });
    }
    if !localized_valid(&index.title) {
        return Err(IndexParseFailure {
            path: "$.title".into(),
            reason: "must be localized text".into(),
            message: "title must be localized text".into(),
        });
    }
    let mut names = BTreeMap::new();
    for (position, plugin) in index.plugins.iter_mut().enumerate() {
        let path = format!("$.plugins[{position}]");
        if names.insert(plugin.name.clone(), ()).is_some() {
            return Err(IndexParseFailure {
                path: format!("{path}.name"),
                reason: "duplicate package name".into(),
                message: "duplicate package name".into(),
            });
        }
        if plugin.versions.is_empty() {
            return Err(IndexParseFailure {
                path: format!("{path}.versions"),
                reason: "must not be empty".into(),
                message: "versions must not be empty".into(),
            });
        }
        if let Some(category) = &plugin.metadata.category {
            if !index.metadata.categories.contains_key(category) {
                return Err(IndexParseFailure {
                    path: format!("{path}.metadata.category"),
                    reason: "undeclared category".into(),
                    message: "undeclared category".into(),
                });
            }
        }
        for label in &plugin.metadata.labels {
            if !index.metadata.labels.contains_key(label) {
                return Err(IndexParseFailure {
                    path: format!("{path}.metadata.labels"),
                    reason: "undeclared label".into(),
                    message: "undeclared label".into(),
                });
            }
        }
        for key in plugin.metadata.sort_keys.keys() {
            if !index.metadata.sort_keys.contains_key(key) {
                return Err(IndexParseFailure {
                    path: format!("{path}.metadata.sortKeys"),
                    reason: "undeclared sort key".into(),
                    message: "undeclared sort key".into(),
                });
            }
        }
        if let Some(repository) = &plugin.repository {
            if !valid_url(&repository.url, false)
                || repository
                    .directory
                    .as_deref()
                    .is_some_and(|d| !valid_posix_relative(d))
            {
                return Err(IndexParseFailure {
                    path: format!("{path}.repository"),
                    reason: "invalid repository".into(),
                    message: "invalid repository".into(),
                });
            }
        }
        let mut seen = BTreeMap::new();
        for (version_index, version) in plugin.versions.iter().enumerate() {
            let vpath = format!("{path}.versions[{version_index}]");
            let parsed = Version::parse(&version.version).map_err(|_| IndexParseFailure {
                path: format!("{vpath}.version"),
                reason: "must be exact semver".into(),
                message: "version must be exact semver".into(),
            })?;
            if parsed.to_string() != version.version
                || seen.insert(version.version.clone(), ()).is_some()
            {
                return Err(IndexParseFailure {
                    path: format!("{vpath}.version"),
                    reason: "must be exact unique semver".into(),
                    message: "version must be exact unique semver".into(),
                });
            }
            match &version.source {
                MarketSource::Npm { registry } => {
                    if registry
                        .as_deref()
                        .is_some_and(|url| !valid_url(url, false))
                    {
                        return Err(IndexParseFailure {
                            path: format!("{vpath}.source.registry"),
                            reason: "invalid registry".into(),
                            message: "invalid registry".into(),
                        });
                    }
                }
                MarketSource::Git { url, commit, path } => {
                    if !valid_url(url, false)
                        || commit.len() != 40
                        || !commit
                            .chars()
                            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                        || path.as_deref().is_some_and(|p| !valid_posix_relative(p))
                    {
                        return Err(IndexParseFailure {
                            path: format!("{vpath}.source"),
                            reason: "invalid git source".into(),
                            message: "invalid git source".into(),
                        });
                    }
                }
            }
        }
        plugin.versions.sort_by(|a, b| {
            Version::parse(&b.version)
                .unwrap()
                .cmp(&Version::parse(&a.version).unwrap())
        });
        if let Some(icon) = &plugin.icon {
            if !icon.starts_with("data:") && !valid_url(icon, false) {
                if valid_posix_relative(icon) {
                    if let Ok(base) = Url::parse(base_url) {
                        plugin.icon = base.join(icon).ok().map(|u| u.to_string());
                    }
                } else {
                    return Err(IndexParseFailure {
                        path: format!("{path}.icon"),
                        reason: "invalid icon URL".into(),
                        message: "invalid icon URL".into(),
                    });
                }
            }
        }
    }
    Ok(index)
}

/// Decode strict UTF-8, parse JSON, and validate format 1. `$` covers UTF-8/JSON errors.
pub fn parse_index_body(body: &[u8], url: &str) -> IndexParseResult {
    let Ok(text) = std::str::from_utf8(body) else {
        return fail("$", "must be UTF-8");
    };
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => return fail("$", format!("must be JSON: {error}")),
    };
    let index: MarketIndex = match serde_json::from_value(value) {
        Ok(index) => index,
        Err(error) => return fail("$", format!("must be a format-1 index: {error}")),
    };
    match validate_index(index, url) {
        Ok(index) => IndexParseResult::Ok(index),
        Err(error) => IndexParseResult::Err(error),
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum IndexUrlError {
    #[error("Not an absolute URL: {url}")]
    NotAbsolute { url: String },
    #[error("Index URLs use http or https: {url}")]
    Scheme { url: String },
    #[error("Index URLs carry no credentials or fragment: {url}")]
    CredentialsOrFragment { url: String },
    #[error("Invalid Git index source: {reason}")]
    Git { reason: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GitMarketIndexSource {
    pub url: String,
    pub repository: String,
    pub path: String,
    pub ref_name: Option<String>,
}

/// Parse explicit `git+https`/`git+ssh` market index addresses.
pub fn parse_git_market_index_source(input: &str) -> Result<GitMarketIndexSource, IndexUrlError> {
    let text = input.trim();
    let Some(rest) = text.strip_prefix("git+") else {
        return Err(IndexUrlError::Git {
            reason: "missing git+ scheme".into(),
        });
    };
    let (remote, query) = rest.split_once('?').unwrap_or((rest, ""));
    if !(remote.starts_with("https://")
        || remote.starts_with("ssh://")
        || remote.starts_with("git@"))
    {
        return Err(IndexUrlError::Git {
            reason: "unsupported remote".into(),
        });
    }
    let mut path = "index.json".to_owned();
    let mut ref_name = None;
    for option in query.split('&').filter(|part| !part.is_empty()) {
        let Some((key, value)) = option.split_once('=') else {
            return Err(IndexUrlError::Git {
                reason: "malformed option".into(),
            });
        };
        match key {
            "path" if valid_posix_relative(value) => path = value.into(),
            "ref"
                if !value.is_empty()
                    && (value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'))) =>
            {
                ref_name = Some(value.into())
            }
            _ => {
                return Err(IndexUrlError::Git {
                    reason: format!("unsupported or invalid option `{key}`"),
                });
            }
        }
    }
    let repository = remote
        .trim_end_matches(".git")
        .trim_end_matches('/')
        .to_owned();
    let mut url = format!("git+{repository}");
    let mut options = Vec::new();
    if path != "index.json" {
        options.push(format!("path={path}"))
    }
    if let Some(reference) = &ref_name {
        options.push(format!("ref={reference}"))
    }
    if !options.is_empty() {
        url.push('?');
        url.push_str(&options.join("&"));
    }
    Ok(GitMarketIndexSource {
        url,
        repository,
        path,
        ref_name,
    })
}

/// Validate and normalize one direct HTTP(S) or explicit Git index source URL.
pub fn normalize_index_url(text: &str) -> Result<String, IndexUrlError> {
    if text.trim_start().starts_with("git+") {
        return parse_git_market_index_source(text.trim()).map(|source| source.url);
    }
    let trimmed = text.trim();
    let url = Url::parse(trimmed).map_err(|_| IndexUrlError::NotAbsolute {
        url: trimmed.into(),
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(IndexUrlError::Scheme {
            url: trimmed.into(),
        });
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(IndexUrlError::CredentialsOrFragment {
            url: trimmed.into(),
        });
    }
    Ok(url.to_string())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MarketSort {
    Index,
    Relevance,
    Published {
        direction: SortDirection,
    },
    Key {
        id: String,
        direction: SortDirection,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct MarketQuery {
    pub text: Option<String>,
    pub category: Option<String>,
    pub labels: Vec<String>,
    pub sort: MarketSort,
    pub offset: usize,
    pub limit: usize,
    pub refresh: bool,
    pub fetched_at: Option<u64>,
}

fn localized_variants(value: Option<&LocalizedText>) -> Vec<String> {
    match value {
        Some(Value::String(text)) => vec![text.clone()],
        Some(Value::Object(values)) => values
            .values()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}
fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}
/// NFKC search terms. CJK runs yield overlapping pairs and their final character.
pub fn search_terms(text: &str) -> Vec<String> {
    let normalized: String = text.nfkc().collect();
    let mut runs = Vec::<String>::new();
    let mut current = String::new();
    let mut current_cjk = false;
    for c in normalized.chars() {
        if c.is_alphanumeric() {
            let kind = cjk(c);
            if !current.is_empty() && kind != current_cjk {
                runs.push(std::mem::take(&mut current));
            }
            current_cjk = kind;
            current.push(c);
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current)
    }
    runs.into_iter()
        .flat_map(|run| {
            if !run.chars().next().is_some_and(cjk) {
                return vec![run];
            }
            let chars: Vec<char> = run.chars().collect();
            let mut terms: Vec<String> = chars.windows(2).map(|w| w.iter().collect()).collect();
            if let Some(last) = chars.last() {
                terms.push(last.to_string())
            }
            terms
        })
        .collect()
}
fn edit_distance_at_most(a: &str, b: &str, max: usize) -> bool {
    if a == b || b.starts_with(a) {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > max {
        return false;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            row.push(
                (prev[j] + usize::from(ca != cb))
                    .min(prev[j + 1] + 1)
                    .min(row[j] + 1),
            );
        }
        prev = row;
    }
    prev[b.len()] <= max
}
fn term_matches(term: &str, text: &str) -> bool {
    let lower = term.to_lowercase();
    search_terms(&text.to_lowercase()).iter().any(|candidate| {
        candidate.starts_with(&lower)
            || (lower.chars().count() >= 4 && edit_distance_at_most(&lower, candidate, 2))
    })
}

pub struct MarketSearch<'a> {
    pub index: &'a MarketIndex,
}
impl<'a> MarketSearch<'a> {
    fn searchable(plugin: &MarketPlugin) -> String {
        let taxonomy = Vec::new();
        [
            vec![plugin.name.clone()],
            localized_variants(plugin.title.as_ref()),
            plugin.metadata.keywords.clone(),
            localized_variants(plugin.description.as_ref()),
            plugin.author.clone().into_iter().collect(),
            taxonomy,
        ]
        .concat()
        .join("\n")
    }
    /// Select and order every plugin matching a query, without paging.
    pub fn select(&self, query: &MarketQuery) -> Vec<&'a MarketPlugin> {
        let terms = search_terms(query.text.as_deref().unwrap_or(""));
        let mut scored: Vec<(usize, usize)> = self
            .index
            .plugins
            .iter()
            .enumerate()
            .filter_map(|(position, plugin)| {
                let metadata = &plugin.metadata;
                if query
                    .category
                    .as_ref()
                    .is_some_and(|category| metadata.category.as_ref() != Some(category))
                {
                    return None;
                }
                if !query
                    .labels
                    .iter()
                    .all(|label| metadata.labels.contains(label))
                {
                    return None;
                }
                if terms.is_empty() {
                    return Some((position, 0));
                }
                let searchable = Self::searchable(plugin);
                let score = terms
                    .iter()
                    .map(|term| {
                        let multiplier = if term_matches(term, &plugin.name) {
                            3
                        } else if localized_variants(plugin.title.as_ref())
                            .iter()
                            .any(|v| term_matches(term, v))
                        {
                            3
                        } else if plugin
                            .metadata
                            .keywords
                            .iter()
                            .any(|v| term_matches(term, v))
                        {
                            2
                        } else if term_matches(term, &searchable) {
                            1
                        } else {
                            0
                        };
                        multiplier
                    })
                    .sum();
                if score > 0
                    && terms.iter().all(|term| {
                        term_matches(term, &searchable) || term_matches(term, &plugin.name)
                    })
                {
                    Some((position, score))
                } else {
                    None
                }
            })
            .collect();
        match &query.sort {
            MarketSort::Index => scored.sort_by_key(|(position, _)| *position),
            MarketSort::Relevance => scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0))),
            MarketSort::Published { direction } | MarketSort::Key { direction, .. } => {
                let asc = *direction == SortDirection::Asc;
                scored.sort_by(|a, b| {
                    let value = |position: usize, missing_high: bool| -> Option<f64> {
                        let plugin = &self.index.plugins[position];
                        match &query.sort {
                            MarketSort::Published { .. } => Some(
                                plugin
                                    .versions
                                    .iter()
                                    .map(|v| v.publish_timestamp)
                                    .max()
                                    .unwrap_or(0) as f64,
                            ),
                            MarketSort::Key { id, .. } => plugin
                                .metadata
                                .sort_keys
                                .get(id)
                                .copied()
                                .or(if missing_high { None } else { None }),
                            _ => None,
                        }
                    };
                    let av = value(a.0, true);
                    let bv = value(b.0, true);
                    match (av, bv) {
                        (None, None) => a.0.cmp(&b.0),
                        (None, _) => std::cmp::Ordering::Greater,
                        (_, None) => std::cmp::Ordering::Less,
                        (Some(x), Some(y)) => (if asc {
                            x.partial_cmp(&y)
                        } else {
                            y.partial_cmp(&x)
                        })
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(a.0.cmp(&b.0)),
                    }
                });
            }
        }
        scored
            .into_iter()
            .map(|(position, _)| &self.index.plugins[position])
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginDetailOrigin {
    Locale,
    Readme,
    Repository,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PluginDetail {
    Found {
        origin: PluginDetailOrigin,
        markdown: String,
        document: PluginDetailDocumentId,
    },
    None,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DetailFailureReason {
    TooLarge,
    Network,
    Denied,
    GitUnavailable,
    Invalid,
    FileMissing,
}

/// Relative detail image paths stay beside their document and never escape it.
pub fn detail_file_path(document_path: &str, requested: &str) -> Option<String> {
    if requested.starts_with(['/', '\\'])
        || requested
            .split(['/', '\\'])
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    let base = document_path.rsplit_once('/')?.0;
    Some(format!("{base}/{requested}"))
}

/// Choose locale detail first, then package README, then repository README.
pub fn choose_detail_origin(
    locale_detail: Option<&str>,
    package_readme_exists: bool,
    repository_readme_exists: bool,
) -> Option<PluginDetailOrigin> {
    if locale_detail.is_some_and(|path| valid_posix_relative(path)) {
        Some(PluginDetailOrigin::Locale)
    } else if package_readme_exists {
        Some(PluginDetailOrigin::Readme)
    } else if repository_readme_exists {
        Some(PluginDetailOrigin::Repository)
    } else {
        None
    }
}

/// Cache of immutable fetched index bodies keyed by source URL and fetch timestamp.
#[derive(Debug, Default)]
pub struct MarketRepositoryCache {
    entries: HashMap<(String, u64), Vec<u8>>,
    order: Vec<(String, u64)>,
    capacity: usize,
}
impl MarketRepositoryCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            capacity,
        }
    }
    pub fn insert(&mut self, url: &str, fetched_at: u64, body: Vec<u8>) {
        let key = (url.to_owned(), fetched_at);
        if !self.entries.contains_key(&key) {
            self.order.push(key.clone())
        }
        self.entries.insert(key, body);
        while self.order.len() > self.capacity {
            let stale = self.order.remove(0);
            self.entries.remove(&stale);
        }
    }
    pub fn get(&self, url: &str, fetched_at: u64) -> Option<&[u8]> {
        self.entries
            .get(&(url.to_owned(), fetched_at))
            .map(Vec::as_slice)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketInstallTarget {
    pub spec: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}

/// Build the arguments that install one exact version.
pub fn market_install_target(name: &str, version: &MarketVersion) -> MarketInstallTarget {
    match &version.source {
        MarketSource::Npm { registry } => MarketInstallTarget {
            spec: format!("{name}@{}", version.version),
            registry: registry.clone(),
        },
        MarketSource::Git { url, commit, path } => {
            let repository = if url.ends_with(".git") {
                url.clone()
            } else {
                format!("{url}.git")
            };
            let path = path
                .as_deref()
                .map(|path| format!("&path:/{path}"))
                .unwrap_or_default();
            MarketInstallTarget {
                spec: format!("git+{repository}#{commit}{path}"),
                registry: None,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MarketInstallationStatus {
    NotInstalled,
    Installed,
    UpdateAvailable,
    DifferentVersion,
    Provided,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketInstallation {
    pub status: MarketInstallationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "compatible", rename_all = "camelCase")]
pub enum MarketCompatibility {
    #[serde(rename = "true")]
    Compatible,
    #[serde(rename = "false")]
    Incompatible {
        runtime_version: String,
        requirements: BTreeMap<String, String>,
        exempted: bool,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketListingVersion {
    #[serde(flatten)]
    pub version: MarketVersion,
    pub install: MarketInstallTarget,
    pub compatibility: MarketCompatibility,
    pub update: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketListingEntry {
    #[serde(flatten)]
    pub plugin: MarketPlugin,
    pub versions: Vec<MarketListingVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_version: Option<String>,
    pub installation: MarketInstallation,
}

/// The profile's installation facts about one bundle row, projected narrowly so
/// plugin-manager remains the owner of bundle state.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketBundleProjection {
    pub name: String,
    pub installed: bool,
    pub availability_installation: bool,
    pub version: Option<String>,
}

/// The compatibility of one version, evaluated exactly as installation evaluates it.
pub fn market_compatibility(
    name: &str,
    version: &MarketVersion,
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> MarketCompatibility {
    let mut manifest = serde_json::json!({"name": name, "version": version.version});
    if let Some(dsh) = &version.engines.dsh {
        manifest["engines"] = serde_json::json!({"dsh": dsh});
    }
    match dsh_boot_app_boot::units::u093a::evaluate_plugin_compatibility(
        &manifest,
        exemptions,
        runtime_version,
    ) {
        Ok(None) => MarketCompatibility::Compatible,
        Ok(Some(issue)) => MarketCompatibility::Incompatible {
            runtime_version: issue.runtime_version,
            requirements: issue.requirements.into_iter().collect(),
            exempted: issue.exempted,
        },
        Err(_) => MarketCompatibility::Incompatible {
            runtime_version: runtime_version.into(),
            requirements: BTreeMap::new(),
            exempted: false,
        },
    }
}

/// Installation status measured against the default version, or highest version when none exists.
pub fn market_installation(
    bundle: Option<&MarketBundleProjection>,
    measured_version: &str,
) -> MarketInstallation {
    let Some(bundle) = bundle else {
        return MarketInstallation {
            status: MarketInstallationStatus::NotInstalled,
            installed_version: None,
        };
    };
    if !bundle.installed && !bundle.availability_installation {
        return MarketInstallation {
            status: MarketInstallationStatus::NotInstalled,
            installed_version: None,
        };
    }
    if !bundle.installed {
        return MarketInstallation {
            status: MarketInstallationStatus::Provided,
            installed_version: bundle.version.clone(),
        };
    }
    let Some(installed) = bundle.version.clone() else {
        return MarketInstallation {
            status: MarketInstallationStatus::DifferentVersion,
            installed_version: None,
        };
    };
    if installed == measured_version {
        return MarketInstallation {
            status: MarketInstallationStatus::Installed,
            installed_version: Some(installed),
        };
    }
    let newer = match (Version::parse(&installed), Version::parse(measured_version)) {
        (Ok(installed), Ok(measured)) => measured > installed,
        _ => false,
    };
    MarketInstallation {
        status: if newer {
            MarketInstallationStatus::UpdateAvailable
        } else {
            MarketInstallationStatus::DifferentVersion
        },
        installed_version: Some(installed),
    }
}

/// Annotate one index plugin with per-version compatibility, install targets,
/// default-version selection, and profile installation state. Versions are
/// already sorted descending by validation; compatible is the first compatible
/// stable version when the plugin has any stable version, otherwise the first
/// compatible prerelease.
pub fn market_listing_of(
    plugin: &MarketPlugin,
    bundle: Option<&MarketBundleProjection>,
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> MarketListingEntry {
    let versions: Vec<_> = plugin
        .versions
        .iter()
        .map(|version| MarketListingVersion {
            version: version.clone(),
            install: market_install_target(&plugin.name, version),
            compatibility: market_compatibility(&plugin.name, version, exemptions, runtime_version),
            update: false,
        })
        .collect();
    let has_stable = plugin
        .versions
        .iter()
        .any(|version| Version::parse(&version.version).is_ok_and(|v| v.pre.is_empty()));
    let default_version = versions
        .iter()
        .find(|row| {
            if row.compatibility != MarketCompatibility::Compatible {
                return false;
            }
            let prerelease = Version::parse(&row.version.version).is_ok_and(|v| !v.pre.is_empty());
            !has_stable || !prerelease
        })
        .map(|row| row.version.version.clone());
    let measured = default_version
        .clone()
        .or_else(|| versions.first().map(|row| row.version.version.clone()))
        .unwrap_or_default();
    MarketListingEntry {
        plugin: plugin.clone(),
        versions,
        default_version,
        installation: market_installation(bundle, &measured),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn index() -> MarketIndex {
        let value = json!({"format":1,"title":"Market","metadata":{"categories":{"tools":{"title":"Tools"}},"labels":{"official":{"title":"Official"}},"sortKeys":{"downloads":{"title":"Downloads","order":"desc"}}},"plugins":[{"name":"a","title":"Alpha","metadata":{"category":"tools","labels":["official"],"keywords":["time"],"sortKeys":{"downloads":2}},"versions":[{"version":"1.0.0","publishTimestamp":1,"source":{"type":"npm"},"engines":{}}]},{"name":"b","description":{"en":"Beta"},"metadata":{"sortKeys":{"downloads":1}},"versions":[{"version":"2.0.0","publishTimestamp":2,"source":{"type":"git","url":"https://example.com/x","commit":"0123456789abcdef0123456789abcdef01234567"},"engines":{}}]}]});
        match parse_index_body(
            value.to_string().as_bytes(),
            "https://example.com/index.json",
        ) {
            IndexParseResult::Ok(index) => index,
            IndexParseResult::Err(e) => panic!("{e:?}"),
        }
    }
    #[test]
    fn validates_and_searches_index() {
        let index = index();
        let search = MarketSearch { index: &index };
        let query = MarketQuery {
            text: Some("alph".into()),
            category: Some("tools".into()),
            labels: vec!["official".into()],
            sort: MarketSort::Relevance,
            offset: 0,
            limit: 10,
            refresh: false,
            fetched_at: None,
        };
        let rows = search.select(&query);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "a");
    }
    #[test]
    fn urls_and_git_sources_are_canonicalized() {
        assert_eq!(
            normalize_index_url("https://example.com/index.json").unwrap(),
            "https://example.com/index.json"
        );
        assert!(normalize_index_url("https://user@example.com/x").is_err());
        let git = parse_git_market_index_source(
            "git+https://example.com/repo.git?path=markets/main.json&ref=main",
        )
        .unwrap();
        assert_eq!(git.path, "markets/main.json");
        assert_eq!(git.ref_name.as_deref(), Some("main"));
    }
    #[test]
    fn detail_paths_cannot_escape_document_directory() {
        assert_eq!(
            detail_file_path("details/pkg/readme.md", "img/a.png").as_deref(),
            Some("details/pkg/img/a.png")
        );
        assert_eq!(detail_file_path("details/pkg/readme.md", "../secret"), None);
        assert_eq!(
            choose_detail_origin(Some("detail.md"), true, true),
            Some(PluginDetailOrigin::Locale)
        );
    }
    #[test]
    fn listing_selects_compatible_default_and_install_targets() {
        let mut plugin = index().plugins[0].clone();
        plugin.versions.push(MarketVersion {
            version: "1.1.0-beta.1".into(),
            publish_timestamp: 3,
            source: MarketSource::Npm {
                registry: Some("https://registry.example/".into()),
            },
            engines: MarketEngines::default(),
        });
        let listing = market_listing_of(&plugin, None, &BTreeMap::new(), "1.0.0");
        assert_eq!(listing.default_version.as_deref(), Some("1.0.0"));
        assert_eq!(listing.versions[1].install.spec, "a@1.1.0-beta.1");
        assert_eq!(
            listing.installation.status,
            MarketInstallationStatus::NotInstalled
        );
        let installed = MarketBundleProjection {
            name: "a".into(),
            installed: true,
            availability_installation: false,
            version: Some("0.9.0".into()),
        };
        let listing = market_listing_of(&plugin, Some(&installed), &BTreeMap::new(), "1.0.0");
        assert_eq!(
            listing.installation.status,
            MarketInstallationStatus::UpdateAvailable
        );
    }

    #[test]
    fn cjk_terms_use_pairs_and_final_character() {
        assert_eq!(
            search_terms("プラグイン"),
            vec!["プラ", "ラグ", "グイ", "イン", "ン"]
        );
    }
}
