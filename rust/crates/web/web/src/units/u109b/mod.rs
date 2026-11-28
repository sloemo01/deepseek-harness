use async_trait::async_trait;
pub use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use serde::{Deserialize, Serialize};
use thiserror::Error;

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

#[derive(Clone, Debug, Error)]
#[error("{message}")]
pub struct WebError {
    pub code: &'static str,
    pub message: String,
}

impl WebError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[async_trait]
pub trait FetchProvider: Send + Sync {
    fn id(&self) -> &str;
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
    async fn search(
        &self,
        request: SearchRequest<'_>,
        cancellation: &CancellationToken,
    ) -> Result<SearchResult, WebError>;
}
