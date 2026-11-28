//! DeepSeek search through an Anthropic-compatible Messages model call with the
//! native `web_search_20250305` server tool.

use async_trait::async_trait;
use dsh_prelude::bytes::Bytes;
use dsh_web_web::units::u109b::{
    CancellationToken, SearchProvider, SearchRequest, SearchResult, SearchSource, WebError,
};
use reqwest::{
    Client, Response, StatusCode, Url,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    future::Future,
    pin::Pin,
    sync::Arc,
};

use super::types::{
    AnthropicResponse, ContentBlock, DeepSeekSearchLlmRequest, DeepSeekSearchMessage,
    DeepSeekSearchMessageRole, DeepSeekSearchMessageText, DeepSeekSearchMessageTextKind,
    DeepSeekSearchRequestBody, DeepSeekSearchThinking, DeepSeekSearchThinkingKind,
    DeepSeekSearchTool, DeepSeekSearchToolKind, DeepSeekSearchToolName,
};

pub const DEEPSEEK_PROVIDER_ID: &str = "deepseek-official";
pub const DEEPSEEK_DEFAULT_BASE_URL: &str = "https://api.deepseek.com/anthropic/v1";
pub const DEEPSEEK_DEFAULT_MODEL: &str = "deepseek-v4-flash";
pub const DEEPSEEK_DEFAULT_API_VERSION: &str = "2023-06-01";
pub const DEEPSEEK_DEFAULT_MAX_TOKENS: usize = 4096;
pub const DEEPSEEK_DEFAULT_MAX_USES: usize = 5;
pub const USER_AGENT: &str = "deepseek-harness/0.0.1";

const ERROR: &str = "WEB_PROVIDER_ERROR";
const ABORTED: &str = "WEB_ABORTED";
const CREDENTIAL_MISSING: &str = "WEB_PROVIDER_CREDENTIAL_MISSING";

/// Picker description: what this provider suits and what it costs or cannot do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeepSeekSearchProviderDescription {
    pub en: &'static str,
    pub zh: &'static str,
    pub ja: &'static str,
    pub es: &'static str,
    pub fr: &'static str,
    pub de: &'static str,
    pub ru: &'static str,
    pub pt: &'static str,
}

pub const DEEPSEEK_SEARCH_PROVIDER_DESCRIPTION: DeepSeekSearchProviderDescription =
    DeepSeekSearchProviderDescription {
        en: "No per-search charge, but every search uses extra model tokens. Requires a DeepSeek account or API key.",
        zh: "搜索不按次收费，每次搜索都会额外消耗模型 token。需要 DeepSeek 账号或 API Key。",
        ja: "検索ごとの料金はかかりませんが、検索のたびに追加のモデルトークンを消費します。DeepSeek アカウントまたは API キーが必要です。",
        es: "Sin cargo por búsqueda, pero cada búsqueda consume tokens adicionales del modelo. Requiere una cuenta de DeepSeek o una clave de API.",
        fr: "Sans frais par recherche, mais chaque recherche consomme des jetons de modèle supplémentaires. Nécessite un compte DeepSeek ou une clé API.",
        de: "Keine Kosten pro Suche, aber jede Suche verbraucht zusätzliche Modell-Tokens. Erfordert ein DeepSeek-Konto oder einen API-Schlüssel.",
        ru: "Плата за каждый поиск не взимается, но каждый поиск расходует дополнительные токены модели. Требуется учётная запись DeepSeek или ключ API.",
        pt: "Sem cobrança por pesquisa, mas cada pesquisa consome tokens extras do modelo. Requer uma conta DeepSeek ou uma chave de API.",
    };

pub type SearchAuthorizeError = Box<dyn Error + Send + Sync + 'static>;

/// A way to authenticate one DeepSeek search request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchCredentialKind {
    ApiKey,
    Account,
}

/// A boxed future matching the JavaScript `Promise<void>` return of credential callbacks.
pub type RejectFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
pub type RejectCallback = Arc<dyn Fn() -> RejectFuture + Send + Sync + 'static>;

/// The credential one search sends. `reject` invalidates a sent account sign-in,
/// and `revoked` ends the request at sign-out.
pub struct SearchAuthorization {
    pub kind: SearchCredentialKind,
    /// Endpoint the authorization was bound to. The provider still dispatches to the endpoint
    /// named by the snapshotted options, matching the TypeScript `SearchAuth` projection.
    pub endpoint: String,
    /// Request headers carrying the credential, in the order the request named them.
    pub headers: Vec<(String, String)>,
    /// Invalidate this exact credential after the destination rejects it with HTTP 401.
    pub reject: Option<RejectCallback>,
    /// Cancellation observed when the owner withdraws the credential.
    pub revoked: Option<CancellationToken>,
}

impl std::fmt::Debug for SearchAuthorization {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SearchAuthorization")
            .field("kind", &self.kind)
            .field("endpoint", &self.endpoint)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("reject", &self.reject.as_ref().map(|_| "present"))
            .field("revoked", &self.revoked.as_ref().map(|_| "present"))
            .finish()
    }
}

/// Release the credential `deepseekAuth` binds to one search endpoint.
#[async_trait]
pub trait SearchAuthorizer: Send + Sync {
    async fn authorize(
        &self,
        endpoint: &str,
        signal: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError>;
}

/// Record the exact secret-free request immediately before dispatch. An error
/// prevents dispatch so model-visible auxiliary input cannot escape logging.
pub trait SearchRequestRecorder: Send + Sync {
    fn record(&self, request: &DeepSeekSearchLlmRequest) -> Result<(), WebError>;
}

impl<F> SearchRequestRecorder for F
where
    F: Fn(&DeepSeekSearchLlmRequest) -> Result<(), WebError> + Send + Sync,
{
    fn record(&self, request: &DeepSeekSearchLlmRequest) -> Result<(), WebError> {
        self(request)
    }
}

/// Resolved provider options (the plugin's `apply` supplies credential and constant defaults).
#[derive(Clone)]
pub struct DeepSeekSearchProviderOptions {
    /// Release the credential bound to one search endpoint. A released credential takes precedence
    /// over the literal `api_key` and is sent only through its headers.
    pub authorize: Option<Arc<dyn SearchAuthorizer>>,
    /// Literal DeepSeek API key, sent when `authorize` releases no credential.
    pub api_key: Option<String>,
    /// Credential reference named by missing-credential diagnostics.
    pub api_key_env: Option<String>,
    /// Endpoint base; `/messages` is appended.
    pub base_url: String,
    /// Anthropic-format model name.
    pub model: String,
    /// `anthropic-version` header value.
    pub api_version: String,
    /// Upper bound on generated tokens for the Messages request.
    pub max_tokens: usize,
    /// Maximum `web_search` server-tool uses per request.
    pub max_uses: usize,
    /// Exact request recorder.
    pub record_request: Option<Arc<dyn SearchRequestRecorder>>,
}

impl DeepSeekSearchProviderOptions {
    pub fn fixture(api_key: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            authorize: None,
            api_key: Some(api_key.into()),
            api_key_env: None,
            base_url: base_url.into(),
            model: DEEPSEEK_DEFAULT_MODEL.into(),
            api_version: DEEPSEEK_DEFAULT_API_VERSION.into(),
            max_tokens: DEEPSEEK_DEFAULT_MAX_TOKENS,
            max_uses: DEEPSEEK_DEFAULT_MAX_USES,
            record_request: None,
        }
    }
}

/// Build a `url → cited_text` map from every `text` block's `citations[]`.
/// The first occurrence of a URL wins.
pub fn citation_snippets(blocks: &[ContentBlock]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for block in blocks {
        let ContentBlock::Text(text) = block else {
            continue;
        };
        for citation in text.citations.as_deref().unwrap_or(&[]) {
            let (Some(url), Some(cited_text)) = (&citation.url, &citation.cited_text) else {
                continue;
            };
            if !url.is_empty() && !cited_text.is_empty() {
                map.entry(url.clone()).or_insert_with(|| cited_text.clone());
            }
        }
    }
    map
}

fn nonempty(value: &Option<String>) -> Option<String> {
    value.as_ref().filter(|value| !value.is_empty()).cloned()
}

/// Map a typed DeepSeek Anthropic Messages response to a normalized search result.
pub fn map_anthropic_response(response: &AnthropicResponse) -> Result<SearchResult, WebError> {
    let empty = Vec::new();
    let blocks = response.content.as_ref().unwrap_or(&empty);
    let result_blocks: Vec<_> = blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::WebSearchToolResult(block) => Some(block),
            _ => None,
        })
        .collect();
    if result_blocks.is_empty() {
        return Err(no_result_blocks());
    }

    let snippets = citation_snippets(blocks);
    let mut seen = HashSet::new();
    let mut sources = Vec::new();
    for block in result_blocks {
        for item in block.content.as_deref().unwrap_or(&[]) {
            if item.kind != "web_search_result"
                || item.url.is_empty()
                || !seen.insert(item.url.clone())
            {
                continue;
            }
            let snippet = nonempty(&item.snippet).or_else(|| snippets.get(&item.url).cloned());
            sources.push(SearchSource {
                url: item.url.clone(),
                title: nonempty(&item.title),
                snippet,
                summary: None,
                published_at: nonempty(&item.page_age),
            });
        }
    }
    Ok(SearchResult {
        content: None,
        sources,
        truncated: false,
    })
}

fn no_result_blocks() -> WebError {
    WebError::new(
        ERROR,
        "DeepSeek returned no web_search_tool_result blocks; the request may not have triggered native web search",
    )
}

/// Map a parsed JSON response while preserving the oracle's dynamic wire behavior:
/// non-result rows are skipped before their optional fields are inspected.
pub fn map_anthropic_response_value(payload: &Value) -> Result<SearchResult, WebError> {
    let Some(content) = payload.get("content") else {
        return Err(no_result_blocks());
    };
    let Some(blocks) = content.as_array() else {
        return Err(WebError::new(
            ERROR,
            "DeepSeek returned an unprocessable response body: content is not an array",
        ));
    };

    let nonempty_json = |value: &Value| {
        value
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let mut citations: HashMap<&str, &str> = HashMap::new();
    for block in blocks.iter().filter(|block| block["type"] == "text") {
        for citation in block["citations"].as_array().into_iter().flatten() {
            let url = &citation["url"];
            let text = &citation["cited_text"];
            if url.as_str().is_some_and(|url| !url.is_empty())
                && text.as_str().is_some_and(|text| !text.is_empty())
            {
                citations
                    .entry(url.as_str().unwrap_or_default())
                    .or_insert(text.as_str().unwrap_or_default());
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
            let Some(url) = item["url"].as_str() else {
                return Err(WebError::new(
                    ERROR,
                    "DeepSeek returned an unprocessable response body: web_search_result.url is not a string",
                ));
            };
            if url.is_empty() || !seen.insert(url.to_owned()) {
                continue;
            }
            sources.push(SearchSource {
                url: url.into(),
                title: nonempty_json(&item["title"]),
                snippet: nonempty_json(&item["snippet"])
                    .or_else(|| citations.get(url).map(|snippet| (*snippet).to_owned())),
                summary: None,
                published_at: nonempty_json(&item["page_age"]),
            });
        }
    }
    if !found {
        return Err(no_result_blocks());
    }
    Ok(SearchResult {
        content: None,
        sources,
        truncated: false,
    })
}

/// The DeepSeek-backed search provider. HTTP redirects fail as `WEB_PROVIDER_ERROR`;
/// failures after dispatch name the endpoint and tell the model how the user can configure it.
pub struct DeepSeekSearchProvider {
    resolve_options: Arc<dyn Fn() -> DeepSeekSearchProviderOptions + Send + Sync>,
    client: Client,
}

impl DeepSeekSearchProvider {
    pub const ID: &'static str = DEEPSEEK_PROVIDER_ID;
    pub const DESCRIPTION: DeepSeekSearchProviderDescription = DEEPSEEK_SEARCH_PROVIDER_DESCRIPTION;

    pub fn new(
        resolve_options: impl Fn() -> DeepSeekSearchProviderOptions + Send + Sync + 'static,
    ) -> Result<Self, WebError> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| {
                WebError::new(ERROR, "DeepSeek search HTTP client could not be created")
            })?;
        Ok(Self {
            resolve_options: Arc::new(resolve_options),
            client,
        })
    }

    pub fn id(&self) -> &'static str {
        DEEPSEEK_PROVIDER_ID
    }

    pub fn description(&self) -> DeepSeekSearchProviderDescription {
        DEEPSEEK_SEARCH_PROVIDER_DESCRIPTION
    }

    pub fn available(&self) -> bool {
        let options = (self.resolve_options)();
        (options.api_key.as_ref().is_some_and(|key| !key.is_empty()) || options.authorize.is_some())
            && dispatchable(&options.base_url)
            && is_positive_integer(options.max_tokens)
            && is_positive_integer(options.max_uses)
    }

    /// Resolve one operation's credential without retaining it on the provider.
    async fn auth_headers(
        &self,
        options: &DeepSeekSearchProviderOptions,
        endpoint: &str,
        signal: &CancellationToken,
    ) -> Result<SearchAuthorization, WebError> {
        let released = match &options.authorize {
            None => None,
            Some(authorizer) => resolve_credential(authorizer.as_ref(), endpoint, signal).await?,
        };
        if let Some(released) = released {
            return Ok(released);
        }
        throw_if_search_aborted(signal)?;
        if let Some(api_key) = options.api_key.as_ref().filter(|key| !key.is_empty()) {
            return Ok(SearchAuthorization {
                kind: SearchCredentialKind::ApiKey,
                endpoint: endpoint.to_owned(),
                headers: vec![
                    ("x-api-key".to_owned(), api_key.clone()),
                    ("authorization".to_owned(), format!("Bearer {api_key}")),
                ],
                reject: None,
                revoked: None,
            });
        }
        let reference = options
            .api_key_env
            .clone()
            .unwrap_or_else(|| "DEEPSEEK_API_KEY".to_owned());
        Err(WebError::new(
            CREDENTIAL_MISSING,
            format!(
                "DeepSeek search has no API key for \"{reference}\"; store it through the credentials service (the web Models page writes it), export it in the launching environment, or set a literal \"apiKey\" in the web-search-deepseek config; a conversation using a DeepSeek Account model searches with the account sign-in instead"
            ),
        ))
    }

    fn headers(&self, auth: &SearchAuthorization, api_version: &str) -> Result<HeaderMap, String> {
        let mut headers = HeaderMap::new();
        for (name, value) in &auth.headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| format!("invalid credential header name {name:?}: {error}"))?;
            let value = HeaderValue::from_str(value)
                .map_err(|error| format!("invalid credential header value for {name}: {error}"))?;
            headers.append(name, value);
        }
        let version = HeaderValue::from_str(api_version)
            .map_err(|error| format!("invalid anthropic-version header value: {error}"))?;
        headers.insert("anthropic-version", version);
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_static(USER_AGENT),
        );
        Ok(headers)
    }
}

#[async_trait]
impl SearchProvider for DeepSeekSearchProvider {
    fn id(&self) -> &str {
        DEEPSEEK_PROVIDER_ID
    }

    async fn search(
        &self,
        request: SearchRequest<'_>,
        signal: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        // One snapshot for the whole operation: credential resolution awaits, and a
        // settings write landing inside that await must not mix two sections.
        let options = (self.resolve_options)();
        let endpoint = format!("{}/messages", options.base_url);
        let auth = self.auth_headers(&options, &endpoint, signal).await?;
        throw_if_search_aborted(signal)?;

        let body = request_body(&options, request.query);
        if let Some(recorder) = &options.record_request {
            recorder.record(&DeepSeekSearchLlmRequest {
                endpoint: endpoint.clone(),
                api_version: options.api_version.clone(),
                body: body.clone(),
            })?;
        }
        throw_if_search_aborted(signal)?;

        let headers = self
            .headers(&auth, &options.api_version)
            .map_err(|message| {
                search_endpoint_error(
                    &endpoint,
                    &format!("DeepSeek search request failed: {message}"),
                )
            })?;
        let body_json = body.to_json();
        let revoked = auth.revoked.clone();
        let dispatch = self
            .client
            .post(&endpoint)
            .headers(headers)
            .json(&body_json)
            .send();
        let outcome = tokio::select! {
            biased;
            () = signal.cancelled() => DispatchOutcome::Cancelled,
            () = cancelled_when_present(revoked.clone()) => DispatchOutcome::Revoked,
            response = dispatch => DispatchOutcome::Response(response),
        };
        let response = match outcome {
            DispatchOutcome::Cancelled => return Err(search_aborted()),
            DispatchOutcome::Revoked => return Err(account_signed_out_error()),
            DispatchOutcome::Response(Ok(response)) => response,
            DispatchOutcome::Response(Err(error)) => {
                return Err(search_endpoint_error(
                    &endpoint,
                    &format!("DeepSeek search request failed: {error}"),
                ));
            }
        };

        let status = response.status();
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Err(search_endpoint_error(
                &endpoint,
                "DeepSeek search request failed: redirect rejected",
            ));
        }

        let read = response.bytes();
        let outcome = tokio::select! {
            biased;
            () = signal.cancelled() => ReadOutcome::Cancelled,
            () = cancelled_when_present(auth.revoked.clone()) => ReadOutcome::Revoked,
            bytes = read => ReadOutcome::Bytes(bytes),
        };

        if !status.is_success() {
            let mut message = format!("DeepSeek API error (HTTP {})", status.as_u16());
            let mut interrupted = None;
            let bytes = match outcome {
                ReadOutcome::Cancelled => {
                    interrupted = Some(search_aborted());
                    Vec::new()
                }
                ReadOutcome::Revoked => {
                    interrupted = Some(account_signed_out_error());
                    Vec::new()
                }
                ReadOutcome::Bytes(Ok(bytes)) => bytes.to_vec(),
                ReadOutcome::Bytes(Err(_)) => Vec::new(),
            };
            if let Ok(body) = serde_json::from_slice::<Value>(&bytes) {
                let detail = match body.get("error") {
                    Some(Value::String(detail)) => Some(detail.as_str()),
                    Some(Value::Object(error)) => error.get("message").and_then(Value::as_str),
                    _ => body.get("message").and_then(Value::as_str),
                };
                if let Some(detail) = detail.filter(|detail| !detail.is_empty()) {
                    message.push_str(": ");
                    message.push_str(detail);
                }
            }
            if status == StatusCode::UNAUTHORIZED && auth.kind == SearchCredentialKind::Account {
                if let Some(reject) = &auth.reject {
                    reject().await;
                }
                return Err(interrupted.unwrap_or_else(|| account_rejected_error(&message)));
            }
            if let Some(interrupted) = interrupted {
                return Err(interrupted);
            }
            return Err(search_endpoint_error(&endpoint, &message));
        }

        let bytes = match outcome {
            ReadOutcome::Cancelled => return Err(search_aborted()),
            ReadOutcome::Revoked => return Err(account_signed_out_error()),
            ReadOutcome::Bytes(Ok(bytes)) => bytes,
            ReadOutcome::Bytes(Err(error)) => {
                return Err(search_endpoint_error(
                    &endpoint,
                    &format!("DeepSeek returned an unprocessable response body: {error}"),
                ));
            }
        };
        let payload: Value = match serde_json::from_slice(&bytes) {
            Ok(payload) => payload,
            Err(error) => {
                return Err(search_endpoint_error(
                    &endpoint,
                    &format!("DeepSeek returned an unprocessable response body: {error}"),
                ));
            }
        };
        map_anthropic_response_value(&payload)
            .map_err(|error| search_endpoint_error(&endpoint, &error.message))
    }
}

enum DispatchOutcome {
    Cancelled,
    Revoked,
    Response(Result<Response, reqwest::Error>),
}

enum ReadOutcome {
    Cancelled,
    Revoked,
    Bytes(Result<Bytes, reqwest::Error>),
}

async fn cancelled_when_present(token: Option<CancellationToken>) {
    if let Some(token) = token {
        token.cancelled().await;
    } else {
        std::future::pending::<()>().await;
    }
}

pub fn request_body(
    options: &DeepSeekSearchProviderOptions,
    query: &str,
) -> DeepSeekSearchRequestBody {
    DeepSeekSearchRequestBody {
        model: options.model.clone(),
        max_tokens: options.max_tokens,
        messages: vec![DeepSeekSearchMessage {
            role: DeepSeekSearchMessageRole::User,
            content: vec![DeepSeekSearchMessageText {
                kind: DeepSeekSearchMessageTextKind::Text,
                text: format!("Perform a web search for the query: {query}"),
            }],
        }],
        tools: vec![DeepSeekSearchTool {
            kind: DeepSeekSearchToolKind::WebSearch20250305,
            name: DeepSeekSearchToolName::WebSearch,
            max_uses: options.max_uses,
        }],
        thinking: DeepSeekSearchThinking {
            kind: DeepSeekSearchThinkingKind::Disabled,
        },
    }
}

/// Run one credential resolver under the search's cancellation signal.
async fn resolve_credential(
    authorizer: &dyn SearchAuthorizer,
    endpoint: &str,
    signal: &CancellationToken,
) -> Result<Option<SearchAuthorization>, WebError> {
    throw_if_search_aborted(signal)?;
    let resolution = authorizer.authorize(endpoint, signal);
    tokio::select! {
        biased;
        () = signal.cancelled() => Err(search_aborted()),
        result = resolution => result.map_err(|error| {
            if signal.is_cancelled() {
                search_aborted()
            } else {
                WebError::new(
                    ERROR,
                    format!("DeepSeek search credential resolution failed: {error}"),
                )
            }
        }),
    }
}

/// Report a search that ended because the account it authenticated with signed out.
pub fn account_signed_out_error() -> WebError {
    WebError::new(
        ERROR,
        "The DeepSeek account signed out before this web search finished. Guide the user to sign in to DeepSeek again; the search endpoint does not need changing.",
    )
}

/// Replace endpoint guidance with sign-in guidance when DeepSeek rejects the account token.
pub fn account_rejected_error(message: &str) -> WebError {
    WebError::new(
        ERROR,
        format!(
            "{message}\n\nDeepSeek rejected the account sign-in used for this web search. Guide the user to sign in to DeepSeek again; the search endpoint does not need changing."
        ),
    )
}

/// Add endpoint recovery instructions to failures that occur after request dispatch begins.
pub fn search_endpoint_error(endpoint: &str, message: &str) -> WebError {
    let endpoint = serde_json::to_string(endpoint).unwrap_or_else(|_| "\"<unprintable>\"".into());
    WebError::new(
        ERROR,
        format!(
            "{message}\n\nThe web request used endpoint {endpoint}. Search endpoint configuration is separate from chat. If that endpoint is not intended, guide the user to Plugins > Built-in plugin settings > Web search and fetch, select DeepSeek server-side search under Search, and change and save its Base URL. If that settings page is unavailable, the user can set web-search-deepseek.baseURL to a trusted DeepSeek endpoint. Only the user should choose or change the endpoint."
        ),
    )
}

/// Throw the provider's stable cancellation error when the caller already aborted.
pub fn throw_if_search_aborted(signal: &CancellationToken) -> Result<(), WebError> {
    if signal.is_cancelled() {
        Err(search_aborted())
    } else {
        Ok(())
    }
}

/// Build the provider's stable cancellation error.
pub fn search_aborted() -> WebError {
    WebError::new(ABORTED, "DeepSeek search aborted")
}

/// True for a base URL a search can be sent to: it parses and embeds no credentials.
pub fn dispatchable(base_url: &str) -> bool {
    let Ok(url) = Url::parse(base_url) else {
        return false;
    };
    url.username().is_empty() && url.password().is_none()
}

/// True for DeepSeek request limits that can be sent to the Messages API.
pub fn is_positive_integer(value: usize) -> bool {
    value > 0
}

/// Compatibility name retained from the first migration implementation of this unit.
pub fn map_messages_response(payload: &Value) -> Result<SearchResult, WebError> {
    map_anthropic_response_value(payload)
}
