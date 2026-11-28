//! Host reader of configured plugin market indexes: fetching, validation, caching, and the
//! profile-specific annotation of listings.
//!
//! Ported from `packages/boot/plugin-market/src/index.ts`. The cordis service mounting, Remote
//! procedure exposure, Settings persistence, and Fetch route registration are integration hooks;
//! this module owns the externally visible behavior behind them.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use dsh_prelude::tokio::sync::Mutex;

use crate::units::u099b::detail::{DetailFailure, language_chain, npm_file_source_order};
use crate::units::u099b::detail_files::{NpmFiles, RepositoryFiles};
use crate::units::u099b::index_format::{IndexParseResult, parse_index_body};
use crate::units::u099b::index_url::{
    RemoteError, normalize_index_url, parse_git_market_index_source,
};
use crate::units::u099b::listing::{BundleInfo, listing_of};
use crate::units::u099b::repository_cache::{RepositoryCache, RepositoryCacheOptions};
use crate::units::u099b::search::{MarketSearch, MarketSelection};
use crate::units::u099b::types::{
    MarketIndex, MarketIndexSummary, MarketListingEntry, MarketQuery, MarketSearchResult,
    PluginDetail,
};

/// Largest page `search` returns.
pub const MAX_LIMIT: u64 = 100;

/// The Fetch route serving images beside detail documents.
pub const DETAIL_FILE_PATH: &str = "/api/plugin-market/detail-file";

/// Registries whose packages the public npm file CDNs serve.
pub const PUBLIC_REGISTRIES: [&str; 2] = ["registry.npmjs.org", "registry.npmmirror.com"];

/// Index sources and fetch limits.
#[derive(Debug, Clone)]
pub struct PluginMarketConfig {
    /// Index URLs in display order.
    pub indexes: Vec<String>,
    /// Deadline for an HTTP index or detail file request, including its body.
    pub fetch_timeout_ms: u64,
    /// Largest accepted index body in bytes.
    pub max_bytes: u64,
    /// Lifetime of a successfully read index document, a detail read result, and a repository's
    /// default-branch commit.
    pub cache_ttl_ms: u64,
    /// Largest detail document in bytes.
    pub detail_max_bytes: u64,
    /// Largest image beside a detail document in bytes.
    pub detail_image_max_bytes: u64,
    /// Largest amount in bytes one Git command adds to a partial clone.
    pub detail_repository_max_bytes: u64,
    /// Largest total size of the partial clones.
    pub detail_cache_max_bytes: u64,
    /// Directory of the partial clones.
    pub detail_cache_dir: std::path::PathBuf,
    /// Deadline for a Git index read and for each Git command.
    pub detail_git_timeout_ms: u64,
    /// npm file CDNs read in order.
    pub detail_npm_file_sources: Vec<String>,
    /// Hosts serving the GitLab repository files API.
    pub detail_gitlab_hosts: Vec<String>,
}

impl Default for PluginMarketConfig {
    fn default() -> Self {
        Self {
            indexes: Vec::new(),
            fetch_timeout_ms: 15000,
            max_bytes: 128 * 1024 * 1024,
            cache_ttl_ms: 600000,
            detail_max_bytes: 1024 * 1024,
            detail_image_max_bytes: 5 * 1024 * 1024,
            detail_repository_max_bytes: 50 * 1024 * 1024,
            detail_cache_max_bytes: 500 * 1024 * 1024,
            detail_cache_dir: std::path::PathBuf::new(),
            detail_git_timeout_ms: 60000,
            detail_npm_file_sources: crate::units::u099b::detail::NPM_FILE_SOURCES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            detail_gitlab_hosts: vec!["gitlab.com".to_string()],
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// One fetched index document with its search state.
struct IndexDocument {
    index: Arc<MarketIndex>,
    /// Unix milliseconds.
    fetched_at: u64,
}

struct CachedIndex {
    document: Arc<IndexDocument>,
    expires_at: u64,
}

/// The configured sources as written, each with the refusal that makes it unusable.
pub struct SourceStatus {
    /// The URL as configured.
    pub url: String,
    /// Why this source is unusable.
    pub error: Option<String>,
}

/// Validate the configured source list as `sources()` does: a repeated URL counts once; an
/// unusable source is listed with its error and never fetched.
pub fn source_statuses(indexes: &[String]) -> Vec<SourceStatus> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for url in indexes {
        if !seen.insert(url.clone()) {
            continue;
        }
        match normalize_index_url(url) {
            Ok(canonical) if canonical == *url => result.push(SourceStatus {
                url: url.clone(),
                error: None,
            }),
            Ok(canonical) => result.push(SourceStatus {
                url: url.clone(),
                error: Some(format!(
                    "Index URL is not in canonical form; use {canonical}"
                )),
            }),
            Err(error) => result.push(SourceStatus {
                url: url.clone(),
                error: Some(error.message),
            }),
        }
    }
    result
}

/// Duplicate detection of a new index list, as `setIndexes` performs it.
///
/// `normalized` holds the per-URL normalization results: configured URLs are kept as written, and
/// new URLs are normalized. Returns the repeated URL when one is listed twice by canonical key.
pub fn repeated_index_url(normalized: &[String]) -> Option<String> {
    let keys: Vec<String> = normalized
        .iter()
        .map(|url| match url::Url::parse(url) {
            Ok(parsed) => parsed.to_string(),
            Err(_) => url.clone(),
        })
        .collect();
    for (position, key) in keys.iter().enumerate() {
        if keys[..position].contains(key) {
            return Some(normalized[position].clone());
        }
    }
    None
}

/// Fetches, validates, and caches configured market indexes; annotates entries with the profile's
/// installation facts.
pub struct PluginMarketCore {
    config: PluginMarketConfig,
    cache: Mutex<HashMap<String, CachedIndex>>,
    errors: Mutex<HashMap<String, String>>,
    /// Per-URL fetch serialization: concurrent reads of one URL share one fetch.
    fetch_locks: Mutex<HashMap<String, Arc<dsh_prelude::tokio::sync::Mutex<()>>>>,
    /// The clone cache behind detail and Git index reads.
    pub repositories: Arc<RepositoryCache>,
}

impl PluginMarketCore {
    /// One service core with its configuration.
    pub fn new(config: PluginMarketConfig) -> Self {
        let repositories = Arc::new(RepositoryCache::new(RepositoryCacheOptions {
            dir: config.detail_cache_dir.clone(),
            max_repository_bytes: config.detail_repository_max_bytes,
            max_cache_bytes: config.detail_cache_max_bytes,
            timeout_ms: config.detail_git_timeout_ms,
            ttl_ms: config.cache_ttl_ms,
            transports: vec!["https".into(), "http".into(), "ssh".into()],
            size_poll_ms: 200,
        }));
        Self {
            config,
            cache: Mutex::new(HashMap::new()),
            errors: Mutex::new(HashMap::new()),
            fetch_locks: Mutex::new(HashMap::new()),
            repositories,
        }
    }

    /// The configured sources as written, each with the refusal that makes it unusable.
    pub fn sources(&self) -> Vec<SourceStatus> {
        source_statuses(&self.config.indexes)
    }

    /// Replace the configured index sources, mirroring the committed-update behavior of the
    /// volatile configuration: entries no longer configured drop their cache and error state.
    pub async fn apply_index_update(&self, indexes: Vec<String>) {
        let configured: std::collections::HashSet<String> = source_statuses(&indexes)
            .into_iter()
            .filter(|source| source.error.is_none())
            .map(|source| source.url)
            .collect();
        self.cache
            .lock()
            .await
            .retain(|url, _| configured.contains(url));
        self.errors
            .lock()
            .await
            .retain(|url, _| configured.contains(url));
    }

    /// List the configured index sources without fetching them.
    pub async fn list_indexes(&self) -> Vec<MarketIndexSummary> {
        let cache = self.cache.lock().await;
        let errors = self.errors.lock().await;
        self.sources()
            .into_iter()
            .map(|source| {
                let index = cache
                    .get(&source.url)
                    .map(|cached| cached.document.index.clone());
                let error = source
                    .error
                    .clone()
                    .or_else(|| errors.get(&source.url).cloned());
                MarketIndexSummary {
                    url: source.url,
                    title: index.as_ref().map(|index| index.title.clone()),
                    description: index.as_ref().and_then(|index| index.description.clone()),
                    error,
                }
            })
            .collect()
    }

    /// Validate a page query, mirroring `search`'s argument errors.
    fn validate_query(query: &MarketQuery) -> Result<(), RemoteError> {
        if query.offset > i64::MAX as u64 {
            return Err(RemoteError::new(
                "plugin-market/invalid-query",
                "offset must be a non-negative integer",
                dsh_prelude::serde_json::json!({ "field": "offset", "reason": "range" }),
            ));
        }
        if query.limit < 1 || query.limit > MAX_LIMIT {
            return Err(RemoteError::new(
                "plugin-market/invalid-query",
                format!("limit must be an integer from 1 to {MAX_LIMIT}"),
                dsh_prelude::serde_json::json!({ "field": "limit", "reason": "range" }),
            ));
        }
        Ok(())
    }

    /// The cached or freshly fetched document of a configured index.
    async fn document(
        &self,
        url: &str,
        refresh: bool,
        fetched_at: Option<u64>,
    ) -> Result<Arc<IndexDocument>, RemoteError> {
        let source = self
            .sources()
            .into_iter()
            .find(|candidate| candidate.url == url);
        let Some(source) = source else {
            return Err(RemoteError::new(
                "plugin-market/unknown-index",
                format!("Not a configured index source: {url}"),
                dsh_prelude::serde_json::json!({ "url": url }),
            ));
        };
        if let Some(error) = source.error {
            return Err(RemoteError::new(
                "plugin-market/invalid-index-url",
                error,
                dsh_prelude::serde_json::json!({ "url": url, "reason": "configured" }),
            ));
        }
        let now = now_ms();
        let cached = self
            .cache
            .lock()
            .await
            .get(url)
            .map(|cached| cached.document.clone());
        if let Some(cached) = cached {
            let usable = {
                let cache = self.cache.lock().await;
                cache.get(url).is_some_and(|entry| {
                    entry.expires_at > now || entry.document.fetched_at == fetched_at.unwrap_or(0)
                })
            };
            if !refresh && usable {
                return Ok(cached);
            }
        }
        // Concurrent reads of one URL share one fetch: the second waiter reuses the document the
        // first fetched, because a successful fetch is cached before the lock is released.
        let lock = {
            let mut locks = self.fetch_locks.lock().await;
            locks
                .entry(url.to_string())
                .or_insert_with(|| Arc::new(dsh_prelude::tokio::sync::Mutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;
        if !refresh {
            let now = now_ms();
            let cached = self
                .cache
                .lock()
                .await
                .get(url)
                .map(|cached| cached.document.clone());
            if let Some(cached) = cached {
                let usable = {
                    let cache = self.cache.lock().await;
                    cache.get(url).is_some_and(|entry| {
                        entry.expires_at > now
                            || entry.document.fetched_at == fetched_at.unwrap_or(0)
                    })
                };
                if usable {
                    return Ok(cached);
                }
            }
        }
        self.fetch_shared(url).await
    }

    fn configured(&self, url: &str) -> bool {
        self.sources()
            .iter()
            .any(|source| source.url == url && source.error.is_none())
    }

    /// Fetch one index, sharing concurrent fetches at the caller level; caches successful
    /// documents for `cacheTtlMs` and records fetch failures by URL.
    async fn fetch_shared(&self, url: &str) -> Result<Arc<IndexDocument>, RemoteError> {
        match self.fetch_index(url).await {
            Ok(index) => {
                // Distinct per URL even when two fetches finish within one millisecond.
                let previous = self
                    .cache
                    .lock()
                    .await
                    .get(url)
                    .map(|cached| cached.document.fetched_at)
                    .unwrap_or(0);
                let fetched_at = now_ms().max(previous + 1);
                let document = Arc::new(IndexDocument {
                    index: Arc::new(index),
                    fetched_at,
                });
                if self.configured(url) {
                    self.cache.lock().await.insert(
                        url.to_string(),
                        CachedIndex {
                            document: document.clone(),
                            expires_at: now_ms() + self.config.cache_ttl_ms,
                        },
                    );
                    self.errors.lock().await.remove(url);
                }
                Ok(document)
            }
            Err(error) => {
                if self.configured(url) {
                    self.errors
                        .lock()
                        .await
                        .insert(url.to_string(), error.message.clone());
                }
                Err(error)
            }
        }
    }

    fn fetch_failed(&self, url: &str, reason: impl Into<String>) -> RemoteError {
        let reason = reason.into();
        RemoteError::new(
            "plugin-market/fetch-failed",
            format!("Could not fetch {url}: {reason}"),
            dsh_prelude::serde_json::json!({ "url": url, "reason": reason }),
        )
    }

    async fn fetch_index(&self, url: &str) -> Result<MarketIndex, RemoteError> {
        let bytes = if url.starts_with("git+") {
            self.read_git_index(url).await?
        } else {
            self.fetch_index_body(url).await?
        };
        match parse_index_body(&bytes, url) {
            IndexParseResult::Ok(index) => Ok(*index),
            IndexParseResult::Violation {
                path,
                reason,
                message,
            } => Err(RemoteError::new(
                "plugin-market/invalid-index",
                format!("{url}: {message}"),
                dsh_prelude::serde_json::json!({ "url": url, "path": path, "reason": reason }),
            )),
        }
    }

    async fn read_git_index(&self, url: &str) -> Result<Vec<u8>, RemoteError> {
        let source = parse_git_market_index_source(url)
            .map_err(|error| self.fetch_failed(url, error.0.clone()))?;
        let result = self
            .repositories
            .read_index(
                &source.repository,
                source.ref_.as_deref(),
                &source.path,
                self.config.max_bytes,
            )
            .await;
        match result {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => {
                Err(self.fetch_failed(url, format!("No regular index file at {}", source.path)))
            }
            Err(failure) => Err(self.fetch_failed(url, git_failure_reason(&failure))),
        }
    }

    async fn fetch_index_body(&self, url: &str) -> Result<Vec<u8>, RemoteError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(self.config.fetch_timeout_ms))
            .build()
            .map_err(|error| self.fetch_failed(url, error.to_string()))?;
        let response = client
            .get(url)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|error| self.fetch_failed(url, error.to_string()))?;
        if !response.status().is_success() {
            return Err(self.fetch_failed(url, format!("HTTP {}", response.status().as_u16())));
        }
        let limit = self.config.max_bytes;
        if response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length > limit)
        {
            return Err(self.fetch_failed(url, format!("body exceeds {limit} bytes")));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.fetch_failed(url, error.to_string()))?;
        if bytes.len() as u64 > limit {
            return Err(self.fetch_failed(url, format!("body exceeds {limit} bytes")));
        }
        Ok(bytes.to_vec())
    }

    /// Return one page of the plugins of a configured index that match a query.
    pub async fn search(
        &self,
        url: &str,
        query: &MarketQuery,
        bundles: &[BundleInfo],
        exemptions: &std::collections::BTreeMap<String, Vec<String>>,
        runtime_version: &str,
    ) -> Result<MarketSearchResult, RemoteError> {
        Self::validate_query(query)?;
        let document = self
            .document(
                url,
                query.refresh == Some(true),
                query.fetched_at.map(|v| v as u64),
            )
            .await?;
        let labels: Vec<String> = query.labels.clone().unwrap_or_default();
        let selection = MarketSelection {
            text: query.text.as_deref(),
            category: query.category.as_deref(),
            labels: &labels,
            sort: &query.sort,
        };
        let matching = {
            let mut search = MarketSearch::new(&document.index);
            search.select(&selection)
        };
        let start = query.offset as usize;
        let end = (start + query.limit as usize).min(matching.len());
        let page: Vec<_> = if start >= matching.len() {
            Vec::new()
        } else {
            matching[start..end].to_vec()
        };
        let entries: Vec<MarketListingEntry> = page
            .iter()
            .map(|plugin| listing_of(plugin, bundles, exemptions, runtime_version))
            .collect();
        let next = query.offset + entries.len() as u64;
        Ok(MarketSearchResult {
            url: url.to_string(),
            title: document.index.title.clone(),
            description: document.index.description.clone(),
            metadata: document.index.metadata.clone(),
            fetched_at: document.fetched_at as f64,
            entries,
            total: matching.len(),
            next_offset: if (next as usize) < matching.len() {
                Some(next)
            } else {
                None
            },
        })
    }

    /// Read one plugin of a configured index, using the cached document as `search` does.
    pub async fn entry(
        &self,
        url: &str,
        name: &str,
        bundles: &[BundleInfo],
        exemptions: &std::collections::BTreeMap<String, Vec<String>>,
        runtime_version: &str,
    ) -> Result<Option<MarketListingEntry>, RemoteError> {
        let document = self.document(url, false, None).await?;
        let plugin = document
            .index
            .plugins
            .iter()
            .find(|candidate| candidate.name == name);
        Ok(plugin.map(|plugin| listing_of(plugin, bundles, exemptions, runtime_version)))
    }
}

/// Map a detail failure of a Git index read to the index's fetch failure message.
fn git_failure_reason(failure: &DetailFailure) -> String {
    match failure.reason {
        "denied" => "Git could not read the repository. Check Host Git authentication, repository permissions, and the branch or commit".to_string(),
        "git-unavailable" => "Git is unavailable on the Host".to_string(),
        "network" => "Git could not connect to the repository".to_string(),
        "too-large" => "The Git index file or repository exceeds its size limit".to_string(),
        _ => "Git could not read the index file on the Host".to_string(),
    }
}

/// The language chain of one display language, as `readEntryDetail` validates it.
pub fn detail_languages(language: &str) -> Result<Vec<String>, RemoteError> {
    language_chain(language).map_err(|error| {
        RemoteError::new(
            "plugin-market/invalid-query",
            error.message.clone(),
            dsh_prelude::serde_json::json!({ "field": "language", "reason": "format" }),
        )
    })
}

/// Decide the detail location of one listed version, mirroring `readEntryDetail`'s source logic.
///
/// Returns the npm file CDN ordered source list when the version is npm-installable from a public
/// registry, or the repository/commit coordinates of a Git version.
pub enum DetailSourcePlan {
    /// Read package files from npm CDNs in this order.
    Npm {
        /// CDN order, preferred first.
        sources: Vec<String>,
    },
    /// Read from the pinned Git commit, plus the entry repository when it names another directory.
    Git {
        /// Repository URL of the version source.
        url: String,
        /// Pinned commit.
        commit: String,
        /// Package directory inside the repository.
        dir: String,
    },
    /// No package files; only the entry repository is read.
    RepositoryOnly,
}

/// The npm CDN order for a detail read: configured CDNs with the preferred ones first.
pub fn detail_npm_sources(configured: &[String], preferred: &[String]) -> Vec<String> {
    npm_file_source_order(configured, preferred)
}

/// Files of one published npm version for detail reads.
pub fn npm_detail_files(
    name: &str,
    version: &str,
    sources: Vec<String>,
    timeout_ms: u64,
) -> NpmFiles {
    NpmFiles::new(name, version, sources, timeout_ms)
}

/// Files of one repository for detail reads.
pub fn repository_detail_files(
    repository: crate::units::u099b::detail::RepositoryRef,
    commit: Option<String>,
    timeout_ms: u64,
    gitlab_hosts: Vec<String>,
    cache: Arc<RepositoryCache>,
) -> RepositoryFiles {
    RepositoryFiles::new(repository, commit, timeout_ms, gitlab_hosts, cache)
}

/// Marker re-export for integration: the detail wire type.
pub type WireDetail = PluginDetail;

/// Plan where one listed version's detail is read from, mirroring `readEntryDetail` in
/// `packages/boot/plugin-market/src/index.ts`.
///
/// Returns the detail source decision: Git versions read from their pinned commit; npm versions
/// from a public registry read package files from the CDNs with the entry repository as fallback
/// (`Manifest` when no entry repository exists); npm versions of other registries read only the
/// entry repository.
pub fn plan_detail_source(
    plugin: &crate::units::u099b::types::MarketPlugin,
    version: &crate::units::u099b::types::MarketVersion,
    preferred_npm_sources: &[String],
    configured_npm_sources: &[String],
) -> DetailPlan {
    use crate::units::u099b::detail::repository_of;
    use crate::units::u099b::types::MarketSource;
    let mut repository = plugin.repository.as_ref().and_then(|declared| {
        repository_of(&declared.url).map(|found| crate::units::u099b::detail::RepositoryLocation {
            repository: found,
            directory: declared.directory.clone().unwrap_or_default(),
        })
    });
    match &version.source {
        MarketSource::Git { url, commit, path } => {
            let dir = path.clone().unwrap_or_default();
            if let Some(reference) = repository_of(url) {
                // A repository that names the source directory itself adds nothing to the source.
                if repository.as_ref().is_some_and(|location| {
                    location.repository.url == reference.url && location.directory == dir
                }) {
                    repository = None;
                }
                return DetailPlan::Git {
                    files_repository: reference,
                    commit: commit.clone(),
                    dir,
                    fallback: repository,
                };
            }
            DetailPlan::None
        }
        MarketSource::Npm { registry } => {
            let public = match registry {
                None => true,
                Some(registry) => url::Url::parse(registry)
                    .ok()
                    .and_then(|parsed| parsed.host_str().map(str::to_string))
                    .is_some_and(|host| PUBLIC_REGISTRIES.contains(&host.as_str())),
            };
            if public {
                DetailPlan::Npm {
                    sources: npm_file_source_order(configured_npm_sources, preferred_npm_sources),
                    repository: match repository {
                        Some(location) => DetailRepositoryPlan::At(location),
                        None => DetailRepositoryPlan::Manifest,
                    },
                }
            } else {
                DetailPlan::RepositoryOnly { repository }
            }
        }
    }
}

/// How one version's detail sources resolve.
pub enum DetailPlan {
    /// Read package files from npm CDNs; fall back to the repository.
    Npm {
        /// CDN order, preferred first.
        sources: Vec<String>,
        /// The repository fallback.
        repository: DetailRepositoryPlan,
    },
    /// Read package files of the pinned Git commit; fall back to the entry repository.
    Git {
        /// The repository the commit is read from.
        files_repository: crate::units::u099b::detail::RepositoryRef,
        /// The pinned commit.
        commit: String,
        /// Package directory inside the repository.
        dir: String,
        /// The entry repository fallback when it adds anything.
        fallback: Option<crate::units::u099b::detail::RepositoryLocation>,
    },
    /// Only the entry repository is read.
    RepositoryOnly {
        /// The entry repository, when it exists.
        repository: Option<crate::units::u099b::detail::RepositoryLocation>,
    },
    /// No source provides a detail document.
    None,
}

/// The repository fallback of an npm detail read.
pub enum DetailRepositoryPlan {
    /// A declared repository location.
    At(crate::units::u099b::detail::RepositoryLocation),
    /// Read `repository` from the package's `package.json`.
    Manifest,
}

impl PluginMarketCore {
    /// Read the long description of one listed version of a plugin market entry.
    ///
    /// Mirrors `readEntryDetail` of `packages/boot/plugin-market/src/index.ts`: the Markdown file
    /// the package's locale `meta.detail` names in `language` comes first, then the package's
    /// README, then the README of the entry's `repository`, or for an npm version without one, of
    /// its `package.json` `repository`, at the default branch.
    pub async fn read_entry_detail(
        &self,
        url: &str,
        name: &str,
        version: &str,
        language: &str,
        refresh: bool,
        preferred_npm_sources: &[String],
        reader: &mut crate::units::u099b::detail::DetailReader,
    ) -> Result<PluginDetail, RemoteError> {
        let languages = detail_languages(language)?;
        let document = self.document(url, false, None).await?;
        let plugin = document
            .index
            .plugins
            .iter()
            .find(|candidate| candidate.name == name);
        let listed = plugin.and_then(|plugin| {
            plugin
                .versions
                .iter()
                .find(|candidate| candidate.version == version)
        });
        let (Some(plugin), Some(listed)) = (plugin, listed) else {
            return Err(RemoteError::new(
                "plugin-market/unknown-plugin",
                format!("{url} lists no {name}@{version}"),
                dsh_prelude::serde_json::json!({ "name": name, "version": version }),
            ));
        };
        let plan = plan_detail_source(
            plugin,
            listed,
            preferred_npm_sources,
            &self.config.detail_npm_file_sources,
        );
        // Resolve the location into concrete file sources.
        let gitlab_hosts: Vec<String> = self
            .config
            .detail_gitlab_hosts
            .iter()
            .map(|host| host.to_lowercase())
            .collect();
        let timeout = self.config.fetch_timeout_ms;
        let cache = self.repositories.clone();
        let build_repository_files = |repository: crate::units::u099b::detail::RepositoryRef,
                                      commit: Option<String>| {
            Arc::new(RepositoryFiles::new(
                repository,
                commit,
                timeout,
                gitlab_hosts.clone(),
                cache.clone(),
            )) as Arc<dyn crate::units::u099b::detail::DetailFiles>
        };
        let (files, dir, repository): (
            Option<Arc<dyn crate::units::u099b::detail::DetailFiles>>,
            String,
            crate::units::u099b::detail::DetailRepository,
        ) = match plan {
            DetailPlan::None => return Ok(PluginDetail::None),
            DetailPlan::Npm {
                sources,
                repository: fallback,
            } => {
                let files: Arc<dyn crate::units::u099b::detail::DetailFiles> =
                    Arc::new(NpmFiles::new(name, version, sources, timeout));
                let repository = match fallback {
                    DetailRepositoryPlan::Manifest => {
                        crate::units::u099b::detail::DetailRepository::Manifest
                    }
                    DetailRepositoryPlan::At(location) => {
                        crate::units::u099b::detail::DetailRepository::At(location)
                    }
                };
                (Some(files), String::new(), repository)
            }
            DetailPlan::Git {
                files_repository,
                commit,
                dir,
                fallback,
            } => {
                let files = build_repository_files(files_repository, Some(commit));
                match fallback {
                    Some(location) => (
                        Some(files),
                        dir,
                        crate::units::u099b::detail::DetailRepository::At(location),
                    ),
                    None => (
                        Some(files),
                        dir,
                        crate::units::u099b::detail::DetailRepository::None,
                    ),
                }
            }
            DetailPlan::RepositoryOnly { repository } => match repository {
                None => (
                    None,
                    String::new(),
                    crate::units::u099b::detail::DetailRepository::None,
                ),
                Some(location) => (
                    None,
                    String::new(),
                    crate::units::u099b::detail::DetailRepository::At(location),
                ),
            },
        };
        let location = crate::units::u099b::detail::DetailLocation {
            files,
            dir,
            repository,
        };
        let repository_files = |repository: &crate::units::u099b::detail::RepositoryRef| {
            Some(build_repository_files(repository.clone(), None))
        };
        reader
            .read(&location, &languages, refresh, &repository_files)
            .await
            .map_err(|failure| detail_remote_error(&failure))
    }
}

/// Convert a detail failure to the `plugin-market/detail-unavailable` Remote error.
fn detail_remote_error(failure: &DetailFailure) -> RemoteError {
    RemoteError::new(
        "plugin-market/detail-unavailable",
        failure.message.clone(),
        dsh_prelude::serde_json::json!({ "reason": failure.reason }),
    )
}

/// Answer `GET /api/plugin-market/detail-file?document=<id>&path=<destination>` inputs.
///
/// Mirrors `serveDetailFile`: the cache control of images and the validation of the query; the
/// image bytes themselves are read through the detail reader.
pub enum DetailFileRequest {
    /// Serve the image at this document-relative path.
    Serve {
        /// The document id.
        document: String,
        /// The authored destination.
        path: String,
    },
    /// Malformed request: a missing document or path parameter.
    Invalid,
}

/// Parse the detail-file query parameters.
pub fn detail_file_request(query: &str) -> DetailFileRequest {
    let params: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(query.as_bytes())
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
    match (params.get("document"), params.get("path")) {
        (Some(document), Some(path)) => DetailFileRequest::Serve {
            document: document.clone(),
            path: path.clone(),
        },
        _ => DetailFileRequest::Invalid,
    }
}

/// Normalize the new index list of `setIndexes`: URLs already configured are kept as written, so a
/// client can add or remove sources beside one that `listIndexes` reports as unusable; every other
/// URL is normalized.
///
/// Returns the normalized list, or the repeated URL when one is listed twice by canonical key.
pub fn normalize_set_indexes(
    configured: &[String],
    urls: &[String],
) -> Result<Vec<String>, (String, RemoteError)> {
    let mut normalized = Vec::new();
    for url in urls {
        if configured.contains(url) {
            normalized.push(url.clone());
        } else {
            match normalize_index_url(url) {
                Ok(canonical) => normalized.push(canonical),
                Err(error) => return Err((url.clone(), error)),
            }
        }
    }
    if let Some(repeated) = repeated_index_url(&normalized) {
        return Err((
            repeated.clone(),
            RemoteError::new(
                "plugin-market/invalid-index-url",
                format!("Index source listed twice: {repeated}"),
                dsh_prelude::serde_json::json!({ "url": repeated, "reason": "duplicate" }),
            ),
        ));
    }
    Ok(normalized)
}

/// The failure `setIndexes` raises without the settings service or a profile entry.
pub fn settings_unavailable_error() -> RemoteError {
    RemoteError::new(
        "plugin-market/settings-unavailable",
        "Index sources require the settings service and a profile entry",
        dsh_prelude::serde_json::json!({}),
    )
}
