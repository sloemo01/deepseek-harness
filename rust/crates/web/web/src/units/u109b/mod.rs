use async_trait::async_trait;
pub use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

pub mod runtime;
#[cfg(test)]
mod tests;

pub use runtime::{
    DEEPSEEK_ROUTE_SEARCH_PROVIDER, OTHER_ROUTE_SEARCH_PROVIDER, ProviderRegistration, Volatile,
    WebRuntime, WebRuntimeConfig,
};

/**
 * Translations keyed by lowercase language id with a required English entry.
 * Mirrors `LocalizedText` from `@deepseek-ai/dsh-package-manifest`.
 */
pub type LocalizedText = BTreeMap<String, String>;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WebBody {
    Html { content: String },
    Text { content: String },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FetchResult {
    pub url: String,
    pub status_code: u16,
    pub body: WebBody,
    pub truncated: bool,
}

/**
 * Typed web error with a machine-routable `code` and chained `cause`.
 * Consumers must tolerate provider-specific codes. Shared codes cover unavailable,
 * missing, unusable, ambiguous, or duplicate providers, cancellation, and provider failure;
 * the local fetch provider additionally distinguishes invalid or blocked URLs, redirects,
 * size and timeout limits, and unsupported content types.
 */
#[derive(Clone, Debug, Error)]
#[error("{message}")]
pub struct WebError {
    pub code: &'static str,
    pub message: String,
    /** Display of the chained underlying error, when the failure has one. */
    pub cause: Option<String>,
}

impl WebError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            cause: None,
        }
    }

    /** Attach the chained underlying error's display, mirroring `HarnessError`'s `cause`. */
    pub fn with_cause(mut self, cause: impl std::fmt::Display) -> Self {
        self.cause = Some(cause.to_string());
        self
    }
}

#[async_trait]
pub trait FetchProvider: Send + Sync {
    fn id(&self) -> &str;
    /** Display name of this provider; consumers display `id` when it is omitted. */
    fn title(&self) -> Option<&str> {
        None
    }
    /** Picker description translations; consumers show nothing when it is omitted. */
    fn description(&self) -> Option<LocalizedText> {
        None
    }
    /** Cheap local usability check; must not make network calls. */
    fn available(&self) -> bool {
        true
    }
    /**
     * Whether a fetch made for a model request on the `llm_provider` chat route has a
     * credential to send. Checks configuration only and must not make network calls.
     * The default implementation counts as ready.
     */
    async fn ready(&self, _llm_provider: Option<&str>) -> bool {
        true
    }
    async fn fetch(
        &self,
        url: &str,
        cancellation: &CancellationToken,
    ) -> Result<FetchResult, WebError>;
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchSource {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SearchResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub sources: Vec<SearchSource>,
    pub truncated: bool,
}

impl SearchResult {
    pub fn cap(&mut self, max_results: usize) {
        self.truncated |= self.sources.len() > max_results;
        self.sources.truncate(max_results);
    }
}

pub struct SearchRequest<'a> {
    pub query: &'a str,
    pub max_results: Option<usize>,
}

#[async_trait]
pub trait SearchProvider: Send + Sync {
    fn id(&self) -> &str;
    /** Display name of this provider; consumers display `id` when it is omitted. */
    fn title(&self) -> Option<&str> {
        None
    }
    /** Picker description translations; consumers show nothing when it is omitted. */
    fn description(&self) -> Option<LocalizedText> {
        None
    }
    /** Cheap local usability check; must not make network calls. */
    fn available(&self) -> bool {
        true
    }
    /**
     * Whether a search made for a model request on the `llm_provider` chat route has a
     * credential to send. Checks configuration only and must not make network calls.
     * The default implementation counts as ready.
     */
    async fn ready(&self, _llm_provider: Option<&str>) -> bool {
        true
    }
    async fn search(
        &self,
        request: SearchRequest<'_>,
        cancellation: &CancellationToken,
    ) -> Result<SearchResult, WebError>;
}

/**
 * What one fetch-capable backend is asked to retrieve. The request deliberately
 * omits timeout, format, prompt, and extraction controls.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct FetchRequest {
    pub url: String,
}

/** One registered provider as listed by [`ProviderList`]. */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProviderInfo {
    /** The provider's registry id, the value `search_provider` / `fetch_provider` select. */
    pub id: String,
    /** The provider's display name; absent when the provider declares none. */
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /** The provider's picker description; absent when the provider declares none. */
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
}

/**
 * Every currently registered search and fetch provider, each list in
 * registration order. Availability does not filter the lists: a registered
 * provider whose `available()` answers false is still listed.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProviderList {
    /** Registered search providers. */
    pub search: Vec<ProviderInfo>,
    /** Registered fetch providers. */
    pub fetch: Vec<ProviderInfo>,
}
