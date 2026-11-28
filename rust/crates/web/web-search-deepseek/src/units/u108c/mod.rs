use async_trait::async_trait;
use dsh_web_web::units::u109b::{
    CancellationToken, SearchProvider, SearchRequest, SearchResult, SearchSource, WebError,
};
use dsh_web_web_deepseek_api::units::u112b::{CredentialSource, WebTransport};
use reqwest::{Url, header::HeaderValue};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroUsize,
    sync::Arc,
};

const ERROR: &str = "WEB_PROVIDER_ERROR";

pub trait RequestRecorder: Send + Sync {
    fn record(&self, endpoint: &Url, api_version: &str, body: &Value) -> Result<(), WebError>;
}

pub struct MessagesOptions {
    pub credential: Arc<dyn CredentialSource>,
    pub model: String,
    pub api_version: HeaderValue,
    pub max_tokens: NonZeroUsize,
    pub max_uses: NonZeroUsize,
    pub recorder: Option<Arc<dyn RequestRecorder>>,
}

pub struct MessagesSearchProvider {
    transport: WebTransport,
    options: MessagesOptions,
}

impl MessagesSearchProvider {
    pub const ID: &str = "deepseek-official";
    pub const BASE_URL: &str = "https://api.deepseek.com/anthropic/v1";
    pub const DEFAULT_MODEL: &str = "deepseek-v4-flash";
    pub const DEFAULT_API_VERSION: &str = "2023-06-01";
    pub const DEFAULT_MAX_TOKENS: NonZeroUsize = NonZeroUsize::new(4096).unwrap();
    pub const DEFAULT_MAX_USES: NonZeroUsize = NonZeroUsize::new(5).unwrap();

    pub fn new(options: MessagesOptions) -> Result<Self, WebError> {
        Ok(Self {
            transport: WebTransport::new()?,
            options,
        })
    }
}

#[async_trait]
impl SearchProvider for MessagesSearchProvider {
    fn id(&self) -> &str {
        Self::ID
    }

    async fn search(
        &self,
        request: SearchRequest<'_>,
        token: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        let aborted = || WebError::new("WEB_ABORTED", "DeepSeek search request aborted");
        let source = self.options.credential.as_ref();
        let mut auth = tokio::select! {
            biased;
            () = token.cancelled() => return Err(aborted()),
            auth = source.resolve(token) => auth?,
        }
        .ok_or_else(|| {
            WebError::new(
                "WEB_PROVIDER_CREDENTIAL_MISSING",
                "DeepSeek search has no credential to send",
            )
        })?;
        let body = json!({"model":self.options.model,"max_tokens":self.options.max_tokens,
            "messages":[{"role":"user","content":[{"type":"text","text":format!("Perform a web search for the query: {}", request.query)}]}],
            "tools":[{"type":"web_search_20250305","name":"web_search","max_uses":self.options.max_uses}],
            "thinking":{"type":"disabled"}});
        if token.is_cancelled() {
            return Err(aborted());
        }
        if let Some(recorder) = &self.options.recorder {
            recorder.record(
                &auth.endpoint,
                self.options.api_version.to_str().unwrap_or_default(),
                &body,
            )?;
        }
        auth.headers
            .insert("anthropic-version", self.options.api_version.clone());
        let mut endpoint = auth.endpoint.clone();
        let _ = endpoint.set_username("");
        let _ = endpoint.set_password(None);
        endpoint.set_query(None);
        endpoint.set_fragment(None);
        let failure = |message: &str| {
            WebError::new(
                ERROR,
                format!(
                    "{message}\n\nThe web request used endpoint {}. Search endpoint configuration is separate from chat. If that endpoint is not intended, guide the user to Plugins > Built-in plugin settings > Web search and fetch, select DeepSeek server-side search under Search, and change and save its Base URL. If that settings page is unavailable, the user can set web-search-deepseek.baseURL to a trusted DeepSeek endpoint. Only the user should choose or change the endpoint.",
                    json!(endpoint.as_str())
                ),
            )
        };
        let payload = self
            .transport
            .post_json(source, auth, &body, token, &failure)
            .await?;
        map_messages_response(&payload).map_err(|error| failure(&error.message))
    }
}

pub fn map_messages_response(payload: &Value) -> Result<SearchResult, WebError> {
    let empty = Vec::new();
    let blocks = payload
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let mut citations = HashMap::new();
    let nonempty = |value: &Value| value.is_string() && value.as_str() != Some("");
    for block in blocks.iter().filter(|block| block["type"] == "text") {
        for citation in block["citations"].as_array().into_iter().flatten() {
            let url = &citation["url"];
            let text = &citation["cited_text"];
            if nonempty(url) && nonempty(text) {
                citations
                    .entry(url.as_str().unwrap_or_default())
                    .or_insert(text);
            }
        }
    }
    let mut found = false;
    let mut seen = HashSet::new();
    let mut sources = Vec::new();
    for block in blocks
        .iter()
        .filter(|block| block["type"] == "web_search_tool_result")
    {
        found = true;
        for item in block["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["type"] == "web_search_result")
        {
            let Some(url) = item["url"]
                .as_str()
                .filter(|url| !url.is_empty() && seen.insert(*url))
            else {
                continue;
            };
            let text = |key: &str| {
                item[key]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            sources.push(SearchSource {
                url: url.into(),
                title: text("title"),
                published_at: text("page_age"),
                snippet: text("snippet")
                    .or_else(|| citations.get(url)?.as_str().map(str::to_owned)),
                summary: None,
            });
        }
    }
    if !found {
        return Err(WebError::new(
            ERROR,
            "DeepSeek returned no web_search_tool_result blocks; the request may not have triggered native web search",
        ));
    }
    Ok(SearchResult {
        content: None,
        sources,
        truncated: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_native_blocks_and_keeps_source_order_and_citations() {
        let result = map_messages_response(&json!({"content":[
            {"type":"text","text":"not an answer","citations":[{"url":"https://a.example","cited_text":"citation"}]},
            {"type":"web_search_tool_result","content":[
                {"type":"web_search_result","url":"https://a.example","title":"Alpha","page_age":"today"},
                {"type":"web_search_result","url":"https://a.example","title":"duplicate"},
                {"type":"web_search_result","url":"https://b.example","snippet":"Beta"}
            ]}
        ]})).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({"sources":[
            {"url":"https://a.example","title":"Alpha","snippet":"citation","publishedAt":"today"},
            {"url":"https://b.example","snippet":"Beta"}], "truncated":false})
        );
        assert!(
            map_messages_response(
                &json!({"content":[{"type":"web_search_tool_result","content":[]}]})
            )
            .unwrap()
            .sources
            .is_empty()
        );
        assert_eq!(
            map_messages_response(&json!({"content":[{"type":"text","text":"not searched"}]}))
                .unwrap_err()
                .code,
            ERROR
        );
    }
}
