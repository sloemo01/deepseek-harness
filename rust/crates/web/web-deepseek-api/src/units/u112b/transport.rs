//! Oracle-shaped credential selection and redirect-rejecting JSON transport.
//!
//! The legacy `WebTransport` in `search.rs` remains for the neighboring
//! server-side-search migration. This module carries the transport contract of
//! `packages/web/web-deepseek-api/src/transport.ts` over the native
//! `dsh-account-deepseek-auth` candidate model.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use dsh_web_web::units::u109b::{CancellationToken, WebError};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, StatusCode};
use serde_json::Value;

/// Stable provider failure code used by the web service.
pub const PROVIDER_ERROR: &str = "WEB_PROVIDER_ERROR";
/// Stable cancellation failure code used by the web service.
pub const ABORTED: &str = "WEB_ABORTED";
/// User-Agent of the TypeScript implementation.
pub const USER_AGENT: &str = "deepseek-harness/0.0.1";

/// A way to authenticate a DeepSeek API request: the API key, or the account sign-in.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum DeepSeekAuthKind {
    /// The API key credential kind.
    ApiKey,
    /// The account sign-in credential kind.
    Account,
}

/// A credential-store or authorization lookup failure, preserving the error
/// class name that JavaScript includes in `String(error)`.
#[derive(Debug)]
pub struct CredentialFailure {
    type_name: String,
    message: String,
}

impl CredentialFailure {
    /// A plain JavaScript `Error`-equivalent failure.
    pub fn error(message: impl Into<String>) -> Self {
        Self::named("Error", message)
    }

    /// A failure with an explicit JavaScript error class name.
    pub fn named(type_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            type_name: type_name.into(),
            message: message.into(),
        }
    }

    /// The bare message, without its class prefix.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for CredentialFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.type_name, self.message)
    }
}

impl std::error::Error for CredentialFailure {}

/// A boxed future matching the JavaScript `Promise<void>` settlement of credential callbacks.
/// Rejection is represented as `Err`; dispatch contains it exactly as the oracle's catch does.
pub type BoxedVoidFuture =
    Pin<Box<dyn Future<Output = Result<(), CredentialFailure>> + Send + 'static>>;
/// Invalidate a credential after the destination rejected it with HTTP 401.
pub type RejectCallback = Arc<dyn Fn() -> BoxedVoidFuture + Send + Sync + 'static>;

/// The credential of one kind released for one request, ready to send.
pub struct DeepSeekWebAuthorization {
    /// Kind of the credential.
    pub kind: DeepSeekAuthKind,
    /// Absolute URL the request is sent to.
    pub endpoint: String,
    /// Request headers carrying the credential, in the order the source released them.
    pub headers: Vec<(String, String)>,
    /// Invalidate exactly this credential after HTTP 401.
    pub reject: Option<RejectCallback>,
    /// Aborts when the owner withdraws the credential while requests may carry it.
    pub revoked: Option<CancellationToken>,
}

/// One candidate credential bound to the endpoint it is sent to.
#[async_trait]
pub trait DeepSeekWebCredentialCandidate: Send + Sync {
    /// Kind of the credential.
    fn kind(&self) -> DeepSeekAuthKind;
    /// Absolute URL a request authenticated with this candidate is sent to.
    fn endpoint(&self) -> &str;
    /// API key only: the reference the key is read under.
    fn reference(&self) -> Option<&str> {
        None
    }
    /// Whether `resolve` would release a credential, checked without validating it or contacting
    /// the destination.
    async fn configured(&self) -> Result<bool, CredentialFailure>;
    /// Release the credential, or `None` when none is configured.
    async fn resolve(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Option<DeepSeekWebAuthorization>, CredentialFailure>;
}

/// One credential an operation can send, or a configuration failure that the
/// operation reports when resolution reaches it.
pub enum DeepSeekWebAuthSource {
    /// A candidate produced by `ctx.deepseekAuth` or an integration adapter.
    Candidate(Arc<dyn DeepSeekWebCredentialCandidate>),
    /// A credential kind whose deployment or route settings do not resolve.
    Misconfigured {
        /// Model-facing diagnostic naming the settings and their recovery.
        message: String,
    },
}

/// Credentials of one operation in preference order, plus the diagnostic used
/// when none releases a credential.
pub struct DeepSeekWebAuth {
    /// Candidate credentials, first preferred.
    pub sources: Vec<DeepSeekWebAuthSource>,
    /// Caller-owned missing-credential diagnostic.
    pub missing_credential_message: Option<String>,
}

/// Capability named in endpoint recovery guidance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeepSeekWebSubject {
    /// The Search API.
    Search,
    /// The Fetch API.
    Fetch,
}

impl DeepSeekWebSubject {
    /// The oracle's display spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Search => "Search",
            Self::Fetch => "Fetch",
        }
    }
}

/// User-owned endpoint settings named by dispatch failures.
#[derive(Clone, Debug)]
pub struct DeepSeekWebGuidance {
    /// Capability whose endpoint failed.
    pub subject: DeepSeekWebSubject,
    /// Plugin configuration namespace.
    pub plugin: String,
    /// Whether the endpoint is the capability's own base URL rather than one
    /// derived from a model route.
    pub custom: bool,
    /// Configuration field of the capability's own base URL.
    pub base_url_field: String,
    /// Configuration field of the capability's own credential reference.
    pub api_key_env_field: String,
}

/// One boxed rate-limit or admission wait.
pub type WaitToSend<'a> = Pin<Box<dyn Future<Output = Result<(), WebError>> + Send + 'a>>;
/// One request recorder. It may fail; that failure prevents dispatch unchanged.
pub type RecordRequest<'a> = Box<dyn FnOnce(&str) -> Result<(), WebError> + Send + 'a>;
/// Response projection, equivalent to the oracle's `decode` callback.
pub type Decode<'a, T> = Box<dyn FnOnce(Value) -> Result<T, WebError> + Send + 'a>;

/// One fully resolved web API request before authorization.
pub struct DeepSeekWebRequest<'a, T> {
    /// JSON request body.
    pub body: Value,
    /// Protocol headers without credentials. Later entries replace earlier
    /// case-insensitively, matching object-spread replacement in JavaScript.
    pub headers: Vec<(String, String)>,
    /// Validate and project the response.
    pub decode: Decode<'a, T>,
    /// Endpoint recovery settings.
    pub guidance: DeepSeekWebGuidance,
    /// Record model input before dispatch; a failure prevents dispatch.
    pub record_request: Option<RecordRequest<'a>>,
    /// Wait for permission to send after credentials resolve.
    pub wait_to_send: Option<WaitToSend<'a>>,
}

impl<'a, T> DeepSeekWebRequest<'a, T> {
    /// Build a request with no extra headers, recorder, or admission wait.
    pub fn new(
        body: Value,
        guidance: DeepSeekWebGuidance,
        decode: impl FnOnce(Value) -> Result<T, WebError> + Send + 'a,
    ) -> Self {
        Self {
            body,
            headers: Vec::new(),
            decode: Box::new(decode),
            guidance,
            record_request: None,
            wait_to_send: None,
        }
    }
}

/// Build the redirect-rejecting HTTP client used by both providers.
pub fn deepseek_web_client() -> Result<Client, WebError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| {
            WebError::new(
                PROVIDER_ERROR,
                "DeepSeek web HTTP client could not be created",
            )
        })
}

/// Check synchronously whether an operation has a source to try, without
/// reading credentials.
pub fn has_deepseek_web_credential(auth: &DeepSeekWebAuth) -> bool {
    !auth.sources.is_empty()
}

/// Check whether an operation would find a credential, reading sources in
/// dispatch order. A misconfigured or unreadable source answers false without
/// reading later sources, because dispatch would stop there too.
pub async fn is_deepseek_web_auth_ready(auth: &DeepSeekWebAuth) -> bool {
    for source in &auth.sources {
        match source {
            DeepSeekWebAuthSource::Misconfigured { .. } => return false,
            DeepSeekWebAuthSource::Candidate(candidate) => match candidate.configured().await {
                Ok(true) => return true,
                Ok(false) => {}
                Err(_) => return false,
            },
        }
    }
    false
}

/// Narrow remote JSON to an object, excluding arrays and null.
pub fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// Malformed upstream JSON without embedding response content.
pub fn invalid_response() -> WebError {
    WebError::new(PROVIDER_ERROR, "DeepSeek returned an invalid response body")
}

/// Stable cancellation error of the Search/Fetch transport.
pub fn search_aborted() -> WebError {
    WebError::new(ABORTED, "DeepSeek web request aborted")
}

/// Report a request ended because the owner withdrew the credential it carried.
pub fn credential_withdrawn_error(kind: DeepSeekAuthKind) -> WebError {
    WebError::new(
        PROVIDER_ERROR,
        if kind == DeepSeekAuthKind::Account {
            "The DeepSeek account signed out before this web request finished. Guide the user to sign in to DeepSeek again; the endpoint does not need changing."
        } else {
            "The credential this web request carried was withdrawn before the request finished. Guide the user to check that credential on the Models page."
        },
    )
}

/// Replace endpoint guidance with sign-in guidance when DeepSeek rejects the account token.
pub fn account_rejected_error(message: &str) -> WebError {
    WebError::new(
        PROVIDER_ERROR,
        format!(
            "{message}\n\nDeepSeek rejected the account sign-in used for this web request. Guide the user to sign in to DeepSeek again; the endpoint does not need changing."
        ),
    )
}

/// Add endpoint recovery instructions to failures after dispatch begins.
pub fn search_endpoint_error(
    guidance: &DeepSeekWebGuidance,
    endpoint: &str,
    message: &str,
) -> WebError {
    let subject = guidance.subject.as_str();
    let base_url_field = format!("{}.{}", guidance.plugin, guidance.base_url_field);
    let api_key_env_field = format!("{}.{}", guidance.plugin, guidance.api_key_env_field);
    let recovery = if guidance.custom {
        format!(
            "{subject} sends the API key under {api_key_env_field} to {base_url_field}. If that endpoint is not intended, guide the user to correct {base_url_field} and {api_key_env_field}, or to remove both so {subject} uses the DeepSeek credential of the conversation."
        )
    } else {
        format!(
            "{subject} derives this endpoint from the base URL of the DeepSeek model provider whose credential it uses. If that endpoint is not intended, guide the user to check that provider's base URL on the Models page, or to set {base_url_field} to a trusted DeepSeek endpoint and {api_key_env_field} to the credential reference of its API key."
        )
    };
    WebError::new(
        PROVIDER_ERROR,
        format!(
            "{message}\n\nThe web request used endpoint {}. {recovery} Only the user should choose or change the endpoint.",
            serde_json::to_string(endpoint).expect("serializing a string cannot fail")
        ),
    )
}

/// Resolve the credential of the first present source. Request failures never
/// move to another source, and neither do read failures nor misconfiguration.
async fn authorize(
    auth: &DeepSeekWebAuth,
    token: &CancellationToken,
) -> Result<DeepSeekWebAuthorization, WebError> {
    if token.is_cancelled() {
        return Err(search_aborted());
    }
    for source in &auth.sources {
        if token.is_cancelled() {
            return Err(search_aborted());
        }
        let DeepSeekWebAuthSource::Candidate(candidate) = source else {
            let DeepSeekWebAuthSource::Misconfigured { message } = source else {
                unreachable!()
            };
            return Err(WebError::new("WEB_PROVIDER_MISCONFIGURED", message.clone()));
        };
        let resolution = tokio::select! {
            biased;
            () = token.cancelled() => return Err(search_aborted()),
            resolution = candidate.resolve(token) => resolution,
        };
        match resolution {
            Ok(Some(authorization)) => return Ok(authorization),
            Ok(None) => {}
            Err(error) => {
                if token.is_cancelled() {
                    return Err(search_aborted());
                }
                return Err(WebError::new(
                    PROVIDER_ERROR,
                    format!("DeepSeek web credential resolution failed: {error}"),
                ));
            }
        }
    }
    if token.is_cancelled() {
        return Err(search_aborted());
    }
    Err(WebError::new(
        "WEB_PROVIDER_CREDENTIAL_MISSING",
        auth.missing_credential_message
            .clone()
            .unwrap_or_else(|| "DeepSeek web access has no credential to send".into()),
    ))
}

fn headers_to_map(headers: &[(String, String)]) -> Result<HeaderMap, WebError> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|error| {
            WebError::new(
                PROVIDER_ERROR,
                format!("DeepSeek web credential resolution failed: invalid header name {name:?}: {error}"),
            )
        })?;
        let value = HeaderValue::from_str(value).map_err(|error| {
            WebError::new(
                PROVIDER_ERROR,
                format!("DeepSeek web credential resolution failed: invalid {name} header value: {error}"),
            )
        })?;
        map.insert(name, value);
    }
    Ok(map)
}

fn revoked_wait(revoked: Option<CancellationToken>) -> impl Future<Output = ()> {
    async move {
        if let Some(revoked) = revoked {
            revoked.cancelled().await;
        } else {
            std::future::pending::<()>().await;
        }
    }
}

/// Dispatch one operation using one settings and credential snapshot: one
/// request, with the first present source. Redirect responses fail before any
/// redirect target is contacted.
pub async fn dispatch_deepseek_web<T>(
    client: &Client,
    auth: &DeepSeekWebAuth,
    request: DeepSeekWebRequest<'_, T>,
    token: &CancellationToken,
) -> Result<T, WebError> {
    let DeepSeekWebRequest {
        body,
        headers,
        decode,
        guidance,
        record_request,
        wait_to_send,
    } = request;
    let authorization = authorize(auth, token).await?;
    let endpoint = authorization.endpoint.clone();
    if let Some(wait) = wait_to_send {
        wait.await?;
    }
    if token.is_cancelled() {
        return Err(search_aborted());
    }
    if let Some(record) = record_request {
        record(&endpoint)?;
    }
    if token.is_cancelled() {
        return Err(search_aborted());
    }

    let mut request_headers = headers_to_map(&authorization.headers)?;
    for (name, value) in &headers {
        let parsed_name = HeaderName::from_bytes(name.as_bytes()).map_err(|error| {
            WebError::new(
                PROVIDER_ERROR,
                format!("DeepSeek web request failed: invalid header name {name:?}: {error}"),
            )
        })?;
        let parsed_value = HeaderValue::from_str(value).map_err(|error| {
            WebError::new(
                PROVIDER_ERROR,
                format!("DeepSeek web request failed: invalid {name} header value: {error}"),
            )
        })?;
        request_headers.insert(parsed_name, parsed_value);
    }
    request_headers.insert(
        reqwest::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    request_headers.insert(
        reqwest::header::ACCEPT,
        HeaderValue::from_static("application/json"),
    );
    request_headers.insert(
        reqwest::header::USER_AGENT,
        HeaderValue::from_static(USER_AGENT),
    );

    let withdrawn = || credential_withdrawn_error(authorization.kind);
    let revoked = revoked_wait(authorization.revoked.clone());
    tokio::pin!(revoked);
    let send = client
        .post(&endpoint)
        .headers(request_headers)
        .json(&body)
        .send();
    let mut response = tokio::select! {
        biased;
        () = token.cancelled() => return Err(search_aborted()),
        () = &mut revoked => return Err(withdrawn()),
        response = send => response.map_err(|error| {
            if token.is_cancelled() {
                search_aborted()
            } else if authorization.revoked.as_ref().is_some_and(CancellationToken::is_cancelled) {
                withdrawn()
            } else {
                search_endpoint_error(&guidance, &endpoint, &format!("DeepSeek web request failed: TypeError: {error}"))
            }
        })?,
    };
    let status = response.status();
    if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
        return Err(search_endpoint_error(
            &guidance,
            &endpoint,
            "DeepSeek web request failed: TypeError: fetch failed",
        ));
    }

    let read = async {
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
            bytes.extend_from_slice(&chunk);
        }
        Ok::<Vec<u8>, String>(bytes)
    };
    let read_result = tokio::select! {
        biased;
        () = token.cancelled() => Err(read_cancelled()),
        () = &mut revoked => Err(read_withdrawn()),
        result = read => result.map_err(ReadFailure::Body),
    };
    if status == StatusCode::UNAUTHORIZED
        && let Some(reject) = authorization.reject
    {
        // Invalidation failure never replaces the HTTP rejection that triggered it.
        let _ = reject().await;
    }

    if !status.is_success() {
        let bytes = match read_result {
            Ok(bytes) => bytes,
            Err(ReadFailure::Cancelled) => return Err(search_aborted()),
            Err(ReadFailure::Withdrawn) => return Err(withdrawn()),
            Err(ReadFailure::Body(_)) => Vec::new(),
        };
        let mut message = format!("DeepSeek API error (HTTP {})", status.as_u16());
        if let Ok(body) = serde_json::from_slice::<Value>(json_bytes(&bytes))
            && body.is_object()
        {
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
        if status == StatusCode::UNAUTHORIZED && authorization.kind == DeepSeekAuthKind::Account {
            return Err(account_rejected_error(&message));
        }
        return Err(search_endpoint_error(&guidance, &endpoint, &message));
    }

    let bytes = match read_result {
        Ok(bytes) => bytes,
        Err(ReadFailure::Cancelled) => return Err(search_aborted()),
        Err(ReadFailure::Withdrawn) => return Err(withdrawn()),
        Err(ReadFailure::Body(error)) => {
            return Err(search_endpoint_error(
                &guidance,
                &endpoint,
                &format!("DeepSeek returned an unprocessable response body: {error}"),
            ));
        }
    };
    let payload: Value = serde_json::from_slice(json_bytes(&bytes)).map_err(|error| {
        search_endpoint_error(
            &guidance,
            &endpoint,
            &format!("DeepSeek returned an unprocessable response body: {error}"),
        )
    })?;
    if token.is_cancelled() {
        return Err(search_aborted());
    }
    decode(payload).map_err(|error| {
        if error.code == ABORTED {
            error
        } else {
            search_endpoint_error(&guidance, &endpoint, &error.message)
        }
    })
}

fn json_bytes(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

enum ReadFailure {
    Cancelled,
    Withdrawn,
    Body(String),
}

fn read_cancelled() -> ReadFailure {
    ReadFailure::Cancelled
}

fn read_withdrawn() -> ReadFailure {
    ReadFailure::Withdrawn
}
