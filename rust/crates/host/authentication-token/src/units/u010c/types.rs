//! Narrow HTTP, credential, and peer types consumed by token authentication.
//!
//! `dsh-client-connection`, `dsh-credentials`, and `dsh-host-webserver` are
//! still migration placeholders in this workspace. These types are therefore
//! deliberately small facades over only the facts `packages/host/authentication-token`
//! consumes in TypeScript; the domain-integration pass can adapt the real
//! services to them without changing cookie or wire behavior.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

/// Stable plugin name exported by the TypeScript package.
pub const PLUGIN_NAME: &str = "host-authentication-token";
/// Services the TypeScript plugin declares in `inject`.
pub const INJECT: [&str; 3] = ["connection", "connection.authentication", "credentials"];
/// Exact API launch-token exchange path from `@deepseek-ai/dsh-client-connection`.
pub const CONNECT_PATH: &str = "/connect";
/// Exact webserver route kind registered for `/connect`.
pub const CONNECT_ROUTE_KIND: &str = "exact";
/// Exact webserver authentication mode registered for `/connect`.
pub const CONNECT_ROUTE_AUTH: &str = "anonymous";
/// Exact credential record key `credentialKey('client-connection', 'browser-session')`.
pub const AUTH_RECORD_KEY: &str = "client-connection/browser-session";
/// Query parameter carrying the process launch token.
pub const TOKEN_QUERY: &str = "token";

const DEFAULT_COOKIE_MAX_AGE_DAYS: u64 = 30;

/// Validated plugin configuration. The wire/config spelling remains `cookieMaxAgeDays`.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Absolute browser/API cookie lifetime in days. Schemastery requires an integer of at least one.
    pub cookie_max_age_days: u64,
}

fn default_cookie_max_age_days() -> u64 {
    DEFAULT_COOKIE_MAX_AGE_DAYS
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Fields {
            #[serde(default = "default_cookie_max_age_days")]
            cookie_max_age_days: u64,
        }

        let fields = Fields::deserialize(deserializer)?;
        Config::resolve(Some(fields.cookie_max_age_days)).map_err(serde::de::Error::custom)
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cookie_max_age_days: DEFAULT_COOKIE_MAX_AGE_DAYS,
        }
    }
}

impl Config {
    /// Validate the same numeric contract as `z.natural().min(1).default(30)`.
    pub fn resolve(cookie_max_age_days: Option<u64>) -> Result<Self, AuthenticationTokenError> {
        let days = cookie_max_age_days.unwrap_or(DEFAULT_COOKIE_MAX_AGE_DAYS);
        if days == 0 {
            return Err(AuthenticationTokenError::new(
                "expected number >= 1 but got 0",
            ));
        }
        Ok(Self {
            cookie_max_age_days: days,
        })
    }
}

/// Error type preserving the exact actionable messages produced by this package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticationTokenError {
    message: String,
}

impl AuthenticationTokenError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AuthenticationTokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AuthenticationTokenError {}

impl From<url::ParseError> for AuthenticationTokenError {
    fn from(error: url::ParseError) -> Self {
        Self::new(error.to_string())
    }
}

/// Durable credential-record union as defined by the credentials seam.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum CredentialRecord {
    #[serde(rename = "api-key")]
    ApiKey {
        #[serde(skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        env: Option<BTreeMap<String, String>>,
    },
    #[serde(rename = "grant")]
    Grant { payload: Value },
}

impl CredentialRecord {
    pub fn grant(payload: Value) -> Self {
        Self::Grant { payload }
    }
}

/**
 * Serialized read-modify-write credential port required by browser authentication.
 *
 * This is the narrow local facade for the still-unmigrated credentials service.
 * The implementation must hold its write exclusion while invoking `mutate`;
 * returning `Ok(None)` from `mutate` leaves the current record untouched.
 */
#[async_trait]
pub trait CredentialProviderFacade: Send + Sync {
    async fn modify_record(
        &self,
        key: &str,
        mutate: &mut (
                 dyn FnMut(
            Option<CredentialRecord>,
        ) -> Result<Option<CredentialRecord>, AuthenticationTokenError>
                     + Send
             ),
    ) -> Result<Option<CredentialRecord>, AuthenticationTokenError>;
}

/// In-memory implementation used by tests and by early integration before the durable
/// credentials lane lands. It preserves the required serialized mutation semantics.
#[derive(Clone, Default)]
pub struct InMemoryCredentialProvider {
    records: Arc<Mutex<HashMap<String, CredentialRecord>>>,
}

#[async_trait]
impl CredentialProviderFacade for InMemoryCredentialProvider {
    async fn modify_record(
        &self,
        key: &str,
        mutate: &mut (
                 dyn FnMut(
            Option<CredentialRecord>,
        ) -> Result<Option<CredentialRecord>, AuthenticationTokenError>
                     + Send
             ),
    ) -> Result<Option<CredentialRecord>, AuthenticationTokenError> {
        let mut records = self.records.lock().await;
        let current = records.get(key).cloned();
        let replacement = mutate(current.clone())?;
        if let Some(record) = replacement {
            records.insert(key.to_owned(), record.clone());
            return Ok(Some(record));
        }
        Ok(current)
    }
}

/// Case-insensitive request-header view. Values are the string form consumed by
/// the TypeScript implementation; array-valued Node headers are outside this facade.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestHeaders {
    values: BTreeMap<String, String>,
}

impl RequestHeaders {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl AsRef<str>, value: impl Into<String>) {
        self.values
            .insert(name.as_ref().to_ascii_lowercase(), value.into());
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.values
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

impl<const N: usize> From<[(&str, &str); N]> for RequestHeaders {
    fn from(entries: [(&str, &str); N]) -> Self {
        let mut headers = Self::new();
        for (name, value) in entries {
            headers.insert(name, value);
        }
        headers
    }
}

/// HTTP request facts consumed by trust, token exchange, and admission routing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionTrustRequest {
    pub headers: RequestHeaders,
    pub signal_aborted: bool,
    pub socket_destroyed: bool,
    pub method: Option<String>,
    pub url: Option<String>,
}

impl ConnectionTrustRequest {
    pub fn new(method: impl Into<String>, url: impl Into<String>, host: impl AsRef<str>) -> Self {
        let mut headers = RequestHeaders::new();
        headers.insert("host", host.as_ref());
        Self {
            headers,
            signal_aborted: false,
            socket_destroyed: false,
            method: Some(method.into()),
            url: Some(url.into()),
        }
    }

    pub fn with_cookie(mut self, cookie: impl Into<String>) -> Self {
        self.headers.insert("cookie", cookie);
        self
    }
}

/// TypeScript `ConnectionIndexRequest` adds no facts beyond the current trust request.
pub type ConnectionIndexRequest = ConnectionTrustRequest;

/// A response header value; `Multiple` writes one header line per element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResponseHeaderValue {
    Single(String),
    Multiple(Vec<String>),
}

impl ResponseHeaderValue {
    pub fn single(value: impl Into<String>) -> Self {
        Self::Single(value.into())
    }

    pub fn multiple(values: Vec<String>) -> Self {
        Self::Multiple(values)
    }

    pub fn values(&self) -> Vec<&str> {
        match self {
            Self::Single(value) => vec![value.as_str()],
            Self::Multiple(values) => values.iter().map(String::as_str).collect(),
        }
    }
}

/// Response headers passed to `writeHead`.
pub type ResponseHeaders = BTreeMap<String, ResponseHeaderValue>;

/// Build the `Some(headers)` argument for the normal `writeHead(status, headers)` form.
pub fn response_headers<const N: usize>(
    entries: [(&str, ResponseHeaderValue); N],
) -> Option<ResponseHeaders> {
    Some(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

/// Response operations used by token authentication.
pub trait ConnectionIndexResponse {
    /// `None` preserves the exact `writeHead(status)` form; `Some` is `writeHead(status, headers)`.
    fn write_head(&mut self, status: u16, headers: Option<ResponseHeaders>);
    fn end(&mut self, body: Option<&str>);
}

/// Capturing response useful for tests and for adapting a real webserver response.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapturedResponse {
    pub status: Option<u16>,
    pub headers: Option<ResponseHeaders>,
    pub body: Option<String>,
}

impl CapturedResponse {
    pub fn set_cookies(&self) -> Vec<&str> {
        self.headers
            .as_ref()
            .and_then(|headers| headers.get("set-cookie"))
            .map(ResponseHeaderValue::values)
            .unwrap_or_default()
    }
}

impl ConnectionIndexResponse for CapturedResponse {
    fn write_head(&mut self, status: u16, headers: Option<ResponseHeaders>) {
        self.status = Some(status);
        self.headers = headers;
    }

    fn end(&mut self, body: Option<&str>) {
        self.body = body.map(str::to_owned);
    }
}

/// Opaque API peer identifier crossing the signed-cookie boundary.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId(String);

impl PeerId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Interaction participation declared by one API connection.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionInteractions {
    Answer,
    None,
}

impl ConnectionInteractions {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Answer => "answer",
            Self::None => "none",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_and_rejects_zero_like_schemastery() {
        assert_eq!(
            serde_json::from_value::<Config>(serde_json::json!({}))
                .unwrap()
                .cookie_max_age_days,
            30
        );
        let error = serde_json::from_value::<Config>(serde_json::json!({
            "cookieMaxAgeDays": 0,
        }))
        .unwrap_err();
        assert!(error.to_string().contains("expected number >= 1 but got 0"));
    }
}
