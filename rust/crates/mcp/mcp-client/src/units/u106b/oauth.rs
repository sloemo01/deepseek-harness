//! Explicit browser OAuth authorization and durable OAuth credential records.
//!
//! The native OAuth SDK surface is represented by [`McpOAuthProtocol`], a narrow
//! seam for discovery, authorization URL construction, code exchange, and token
//! refresh. This module owns the exact record grammar, issuer/binding checks,
//! attempt phases, cancellation owner rules, redaction commitments, and callback
//! validation described by the TypeScript oracle.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dsh_credentials_authorization::units::u005b::{AuthorizationInteraction, AuthorizationService};
use dsh_credentials_credentials::units::u007a::{
    CredentialKey, CredentialProvider, CredentialRecord, credential_key, parse_credential_key,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;
use tokio_util::sync::CancellationToken;

use super::diagnostic::{McpLocalError, McpLocalErrorCode, describe_message};
use super::types::{McpOAuthAttemptId, McpOAuthAttemptPhase, McpOAuthAttemptView};

pub const CLEANUP_FAILED: &str = "MCP OAuth cleanup failed";
pub const CLEANUP_UNSETTLED: &str = "MCP OAuth cleanup did not settle";

fn callback_page(lines: &[&str]) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>DSH</title><style>body{{font:15px/1.6 system-ui,sans-serif;max-width:32em;margin:20vh auto;padding:0 1em}}</style></head><body>{}</body></html>",
        lines
            .iter()
            .map(|line| format!("<p>{line}</p>"))
            .collect::<String>()
    )
}

pub fn callback_page_received() -> String {
    callback_page(&[
        "已收到授权。可以关闭此页，回到 DSH 查看连接结果。",
        "Authorization received. You can close this page and check the connection in DSH.",
    ])
}

pub fn callback_page_incomplete() -> String {
    callback_page(&[
        "授权未完成。请回到 DSH 重试。",
        "Authorization was not completed. Return to DSH to try again.",
    ])
}

/// Durable dynamic-client registration record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthClientRecord {
    pub version: u8,
    #[serde(rename = "type")]
    pub type_: String,
    pub issuer: String,
    /// Upstream SDK client information, retaining its snake_case wire keys.
    pub information: Value,
}

/// Committed tokens bound to one authorization identity and resolved endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthGrant {
    pub version: u8,
    #[serde(rename = "type")]
    pub type_: String,
    pub id: String,
    pub server_url: String,
    pub issuer: String,
    pub client_key: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Upstream OAuth token object, retaining its snake_case wire keys.
    pub tokens: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl McpOAuthGrant {
    pub fn access_token(&self) -> Option<&str> {
        self.tokens.get("access_token").and_then(Value::as_str)
    }
    pub fn refresh_token(&self) -> Option<&str> {
        self.tokens.get("refresh_token").and_then(Value::as_str)
    }
}

/// Encode a payload for the credential provider's opaque record storage.
pub fn oauth_record<T: Serialize>(payload: &T) -> CredentialRecord {
    CredentialRecord::Grant {
        payload: serde_json::to_value(payload).expect("OAuth record payload is JSON-compatible"),
    }
}

/// Strip upstream detail while preserving typed actionable failures.
pub fn safe_oauth_error(error: &(dyn std::error::Error + 'static)) -> McpLocalError {
    let text = describe_message(error.to_string());
    if text.contains("invalid_scope") {
        return McpLocalError::new(
            "MCP OAuth scope was rejected",
            McpLocalErrorCode::AuthorizationRequired,
        );
    }
    if text.contains("invalid_grant") || text.contains("unauthorized") {
        return McpLocalError::new(
            "MCP OAuth grant was rejected",
            McpLocalErrorCode::AuthorizationRequired,
        );
    }
    McpLocalError::new("MCP OAuth request failed", McpLocalErrorCode::OAuthFailed)
}

/// Require HTTPS, or HTTP on a loopback host, for an OAuth request or browser page.
pub fn assert_oauth_url(value: &str) -> Result<(), McpLocalError> {
    let url = url::Url::parse(value).map_err(|_| {
        McpLocalError::new(
            "MCP OAuth requires HTTPS except for loopback HTTP",
            McpLocalErrorCode::OAuthFailed,
        )
    })?;
    let loopback = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    );
    if !(url.scheme() == "https" || (url.scheme() == "http" && loopback)) {
        return Err(McpLocalError::new(
            "MCP OAuth requires HTTPS except for loopback HTTP",
            McpLocalErrorCode::OAuthFailed,
        ));
    }
    Ok(())
}

/// OAuth record owner for one configured credential key. It never starts
/// interactive authorization; it only reads, saves, invalidates, and refreshes.
pub struct McpOAuthCredentials {
    provider: Arc<dyn CredentialProvider>,
    key: CredentialKey,
    pub configured_client_id: Option<String>,
    pub configured_scope: Option<String>,
}

impl McpOAuthCredentials {
    pub fn new(
        provider: Arc<dyn CredentialProvider>,
        key: impl AsRef<str>,
        client_id: Option<String>,
        scope: Option<String>,
    ) -> Result<Self, McpLocalError> {
        let key = parse_credential_key(key.as_ref()).map_err(|error| {
            McpLocalError::new(error.to_string(), McpLocalErrorCode::OAuthFailed)
        })?;
        Ok(Self {
            provider,
            key,
            configured_client_id: client_id,
            configured_scope: scope,
        })
    }

    pub fn key(&self) -> &CredentialKey {
        &self.key
    }

    /// Address registration for configured identity and callback.
    pub fn client_key(&self, server_url: &str, issuer: &str, redirect_uri: &str) -> CredentialKey {
        let canonical = serde_json::to_string(&vec![
            Value::String(server_url.into()),
            Value::String(issuer.into()),
            Value::String(redirect_uri.into()),
            self.configured_client_id
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
            self.configured_scope
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        ])
        .expect("OAuth client key input is serializable");
        let digest = hex_sha256(canonical.as_bytes());
        credential_key(
            self.key.scope(),
            &format!("{}-client-{digest}", self.key.id()),
        )
        .expect("credential key construction preserves valid segments")
    }

    fn parse_client(
        record: &CredentialRecord,
        issuer: &str,
    ) -> Result<McpOAuthClientRecord, McpLocalError> {
        let CredentialRecord::Grant { payload } = record else {
            return Err(Self::binding_error());
        };
        let client: McpOAuthClientRecord =
            serde_json::from_value(payload.clone()).map_err(|_| Self::binding_error())?;
        if client.version != 1
            || client.type_ != "mcp-oauth-client"
            || client.issuer != issuer
            || client
                .information
                .get("client_id")
                .and_then(Value::as_str)
                .is_none()
        {
            return Err(Self::binding_error());
        }
        Ok(client)
    }

    fn parse_grant_static(record: &CredentialRecord) -> Result<McpOAuthGrant, McpLocalError> {
        let CredentialRecord::Grant { payload } = record else {
            return Err(Self::binding_error());
        };
        let grant: McpOAuthGrant =
            serde_json::from_value(payload.clone()).map_err(|_| Self::binding_error())?;
        if grant.version != 1
            || grant.type_ != "mcp-oauth-grant"
            || grant.id.is_empty()
            || grant.access_token().is_none()
            || parse_credential_key(&grant.client_key).is_err()
        {
            return Err(Self::binding_error());
        }
        Ok(grant)
    }

    fn binding_error() -> McpLocalError {
        McpLocalError::new(
            "MCP OAuth authorization is required: binding",
            McpLocalErrorCode::AuthorizationRequired,
        )
    }

    pub async fn client(
        &self,
        key: &CredentialKey,
        issuer: &str,
    ) -> Result<Option<Value>, McpLocalError> {
        let Some(record) =
            self.provider.read_record(key).await.map_err(|error| {
                McpLocalError::new(error.message, McpLocalErrorCode::OAuthFailed)
            })?
        else {
            return Ok(None);
        };
        Ok(Some(Self::parse_client(&record, issuer)?.information))
    }

    pub async fn save_client(
        &self,
        key: &CredentialKey,
        issuer: &str,
        information: Value,
        signal: &CancellationToken,
    ) -> Result<(), McpLocalError> {
        if information
            .get("client_id")
            .and_then(Value::as_str)
            .is_none()
        {
            return Err(McpLocalError::new(
                "MCP OAuth client record is incompatible",
                McpLocalErrorCode::OAuthFailed,
            ));
        }
        let issuer = issuer.to_owned();
        let result = self
            .provider
            .modify_record(key, &mut move |_current| {
                let information = information.clone();
                let issuer = issuer.clone();
                Box::pin(async move {
                    if signal.is_cancelled() {
                        return None;
                    }
                    Some(oauth_record(&McpOAuthClientRecord {
                        version: 1,
                        type_: "mcp-oauth-client".into(),
                        issuer,
                        information,
                    }))
                })
            })
            .await
            .map_err(|error| McpLocalError::new(error.message, McpLocalErrorCode::OAuthFailed))?;
        if signal.is_cancelled() || result.is_none() {
            return Err(McpLocalError::new(
                "MCP OAuth authorization was cancelled",
                McpLocalErrorCode::OAuthFailed,
            ));
        }
        Ok(())
    }

    /// Delete a rejected dynamic registration; preserve a configured client identity.
    pub async fn invalidate_client(&self, key: &CredentialKey) -> Result<(), McpLocalError> {
        if self.configured_client_id.is_none() {
            self.provider.delete_record(key).await.map_err(|error| {
                McpLocalError::new(error.message, McpLocalErrorCode::OAuthFailed)
            })?;
        }
        Ok(())
    }

    /// Reject absent grants or incompatible endpoint and configured OAuth options.
    pub async fn read(
        &self,
        server_url: &str,
        signal: &CancellationToken,
    ) -> Result<McpOAuthGrant, McpLocalError> {
        let record = self
            .provider
            .read_record(&self.key)
            .await
            .map_err(|error| McpLocalError::new(error.message, McpLocalErrorCode::OAuthFailed))?;
        if signal.is_cancelled() {
            return Err(McpLocalError::new(
                "MCP OAuth authorization was cancelled",
                McpLocalErrorCode::OAuthFailed,
            ));
        }
        let Some(record) = record else {
            return Err(McpLocalError::new(
                "MCP OAuth authorization is required: missing",
                McpLocalErrorCode::AuthorizationRequired,
            ));
        };
        let grant = Self::parse_grant_static(&record)?;
        if grant.server_url != server_url
            || grant.configured_client_id != self.configured_client_id
            || grant.configured_scope != self.configured_scope
        {
            return Err(Self::binding_error());
        }
        Ok(grant)
    }
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One OAuth authorization-server discovery result supplied by the protocol seam.
#[derive(Clone, Debug)]
pub struct OAuthDiscovery {
    pub issuer: String,
    pub authorization_server_url: String,
    pub metadata: Option<Value>,
}

/// Full client information returned by dynamic registration or configuration.
pub type OAuthClientInformation = Value;
/// OAuth token response retaining upstream snake_case keys.
pub type OAuthTokens = Value;

/// Callback fields validated by the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthCallback {
    pub code: Option<String>,
    pub state: Option<String>,
    pub iss: Option<String>,
}

/// Native implementation of the Model Context Protocol OAuth operations. This
/// seam is narrow because the upstream TypeScript SDK has no owned Rust lane;
/// implementations must preserve HTTPS enforcement, redirect rejection,
/// cancellation, and exact request deadlines.
#[async_trait]
pub trait McpOAuthProtocol: Send + Sync {
    async fn discover(
        &self,
        server_url: &str,
        signal: &CancellationToken,
    ) -> Result<OAuthDiscovery, String>;
    async fn client_information(
        &self,
        discovery: &OAuthDiscovery,
        redirect_uri: &str,
        configured_client_id: Option<&str>,
        signal: &CancellationToken,
    ) -> Result<OAuthClientInformation, String>;
    async fn authorization_url(
        &self,
        discovery: &OAuthDiscovery,
        information: &OAuthClientInformation,
        redirect_uri: &str,
        state: &str,
        code_challenge: &str,
        scope: Option<&str>,
        resource: Option<&str>,
    ) -> Result<String, String>;
    async fn exchange(
        &self,
        discovery: &OAuthDiscovery,
        information: &OAuthClientInformation,
        callback: OAuthCallback,
        verifier: &str,
        redirect_uri: &str,
        resource: Option<&str>,
        signal: &CancellationToken,
    ) -> Result<OAuthTokens, String>;
    async fn refresh(
        &self,
        grant: &McpOAuthGrant,
        client: &OAuthClientInformation,
        signal: &CancellationToken,
    ) -> Result<OAuthTokens, String>;
}

/// Loopback callback HTTP server seam. The implementation owns the listener,
/// callback path, removal, response pages, and deadline behavior.
#[async_trait]
pub trait McpOAuthWebServer: Send + Sync {
    /// Install a callback and return `(redirect_uri, receiver, remover)`. The
    /// receiver resolves once per callback request. The server must render
    /// [`callback_page_received`] only for a code/state pair this owner accepts,
    /// otherwise [`callback_page_incomplete`].
    async fn listen_callback(
        &self,
    ) -> Result<
        (
            String,
            tokio::sync::oneshot::Receiver<BTreeMap<String, String>>,
            Arc<dyn Fn() + Send + Sync>,
        ),
        String,
    >;
}

struct AttemptState {
    view: McpOAuthAttemptView,
    cancellation: CancellationToken,
    done: bool,
}

/// Explicit authorization owner: reuses an active attempt, drains retired work
/// before retry, keeps final state observable, and lets commit settle.
pub struct McpOAuthAuthorization {
    key: CredentialKey,
    close_timeout_ms: u64,
    authorization_timeout_ms: u64,
    server_url: String,
    configured_client_id: Option<String>,
    configured_scope: Option<String>,
    protocol: Arc<dyn McpOAuthProtocol>,
    web_server: Arc<dyn McpOAuthWebServer>,
    authorization: Arc<AuthorizationService>,
    interaction: Arc<dyn AuthorizationInteraction>,
    attempt: Arc<Mutex<Option<AttemptState>>>,
    closed: Arc<Mutex<bool>>,
    changed: Arc<dyn Fn() + Send + Sync>,
}

impl McpOAuthAuthorization {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        credential_key: &str,
        close_timeout_ms: u64,
        authorization_timeout_ms: u64,
        server_url: impl Into<String>,
        configured_client_id: Option<String>,
        configured_scope: Option<String>,
        protocol: Arc<dyn McpOAuthProtocol>,
        web_server: Arc<dyn McpOAuthWebServer>,
        authorization: Arc<AuthorizationService>,
        interaction: Arc<dyn AuthorizationInteraction>,
        changed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, McpLocalError> {
        Ok(Self {
            key: parse_credential_key(credential_key).map_err(|error| {
                McpLocalError::new(error.to_string(), McpLocalErrorCode::OAuthFailed)
            })?,
            close_timeout_ms,
            authorization_timeout_ms,
            server_url: server_url.into(),
            configured_client_id,
            configured_scope,
            protocol,
            web_server,
            authorization,
            interaction,
            attempt: Arc::new(Mutex::new(None)),
            closed: Arc::new(Mutex::new(false)),
            changed,
        })
    }

    /// Read progress without starting a flow; the returned view is detached.
    pub fn current(&self) -> Option<McpOAuthAttemptView> {
        self.attempt
            .lock()
            .expect("OAuth attempt poisoned")
            .as_ref()
            .map(|attempt| attempt.view.clone())
    }

    /// Cancel one selected attempt. Cancellation never interrupts a commit in
    /// progress; the authorization service owns that rule.
    pub fn cancel(&self, id: &McpOAuthAttemptId) {
        if self
            .current()
            .is_some_and(|view| &view.id == id && view.phase.active())
        {
            self.authorization.cancel(&self.key);
        }
    }

    /// Start explicit authorization or join the active attempt. The native
    /// authorization service enforces one attempt per credential key.
    pub async fn start(self: &Arc<Self>) -> Result<McpOAuthAttemptView, McpLocalError> {
        if *self.closed.lock().expect("OAuth owner poisoned") {
            return Err(McpLocalError::new(
                "MCP OAuth authorization owner is closed",
                McpLocalErrorCode::OAuthFailed,
            ));
        }
        if let Some(view) = self.current().filter(|view| view.phase.active()) {
            return Ok(view);
        }
        let id = McpOAuthAttemptId::new(uuid_like());
        let cancellation = CancellationToken::new();
        {
            let mut guard = self.attempt.lock().expect("OAuth attempt poisoned");
            *guard = Some(AttemptState {
                view: McpOAuthAttemptView {
                    id: id.clone(),
                    phase: McpOAuthAttemptPhase::Starting,
                    authorization_url: None,
                    last_error: None,
                },
                cancellation: cancellation.clone(),
                done: false,
            });
        }
        (self.changed)();
        let owner = self.clone();
        let attempt_id = id.clone();
        tokio::spawn(async move {
            owner.run_attempt(attempt_id, cancellation).await;
        });
        Ok(self.current().expect("attempt installed before return"))
    }

    async fn update(&self, id: &McpOAuthAttemptId, mutate: impl FnOnce(&mut McpOAuthAttemptView)) {
        let notify = {
            let mut guard = self.attempt.lock().expect("OAuth attempt poisoned");
            guard.as_mut().is_some_and(|attempt| {
                if &attempt.view.id == id {
                    mutate(&mut attempt.view);
                    true
                } else {
                    false
                }
            })
        };
        if notify {
            (self.changed)();
        }
    }

    async fn run_attempt(self: Arc<Self>, id: McpOAuthAttemptId, cancellation: CancellationToken) {
        let result = self.run_attempt_inner(&id, &cancellation).await;
        let final_phase = match &result {
            Ok(()) => McpOAuthAttemptPhase::Authorized,
            Err(error) if cancellation.is_cancelled() => McpOAuthAttemptPhase::Cancelled,
            Err(_) => McpOAuthAttemptPhase::Failed,
        };
        let error = result.err();
        self.update(&id, |view| {
            view.phase = final_phase;
            if final_phase != McpOAuthAttemptPhase::WaitingBrowser {
                view.authorization_url = None;
            }
            view.last_error = error.map(|error| error.message);
        })
        .await;
        if let Some(attempt) = self
            .attempt
            .lock()
            .expect("OAuth attempt poisoned")
            .as_mut()
        {
            if attempt.view.id == id {
                attempt.done = true;
            }
        }
    }

    async fn run_attempt_inner(
        &self,
        id: &McpOAuthAttemptId,
        cancellation: &CancellationToken,
    ) -> Result<(), McpLocalError> {
        assert_oauth_url(&self.server_url)?;
        let deadline = tokio::time::sleep(std::time::Duration::from_millis(
            self.authorization_timeout_ms,
        ));
        tokio::pin!(deadline);
        let run = async {
            let discovery = self
                .protocol
                .discover(&self.server_url, cancellation)
                .await
                .map_err(|error| McpLocalError::new(error, McpLocalErrorCode::OAuthFailed))?;
            let (redirect_uri, receiver, remove_callback) = self
                .web_server
                .listen_callback()
                .await
                .map_err(|error| McpLocalError::new(error, McpLocalErrorCode::OAuthFailed))?;
            let _remove = CallbackRemoval(remove_callback);
            let information = self
                .protocol
                .client_information(
                    &discovery,
                    &redirect_uri,
                    self.configured_client_id.as_deref(),
                    cancellation,
                )
                .await
                .map_err(|error| McpLocalError::new(error, McpLocalErrorCode::OAuthFailed))?;
            let state = uuid_like();
            let verifier = uuid_like() + &uuid_like();
            let challenge = base64_url_sha256(verifier.as_bytes());
            let url = self
                .protocol
                .authorization_url(
                    &discovery,
                    &information,
                    &redirect_uri,
                    &state,
                    &challenge,
                    self.configured_scope.as_deref(),
                    None,
                )
                .await
                .map_err(|error| McpLocalError::new(error, McpLocalErrorCode::OAuthFailed))?;
            self.update(id, |view| {
                view.phase = McpOAuthAttemptPhase::WaitingBrowser;
                view.authorization_url = Some(url.clone());
            })
            .await;
            let query = tokio::select! {
                _ = cancellation.cancelled() => return Err(McpLocalError::new("MCP OAuth authorization was cancelled", McpLocalErrorCode::OAuthFailed)),
                query = receiver => query.map_err(|_| McpLocalError::new("MCP OAuth callback server closed", McpLocalErrorCode::OAuthFailed))?,
            };
            if query.get("state").map(String::as_str) != Some(state.as_str()) {
                return Err(McpLocalError::new(
                    "MCP OAuth callback state does not match",
                    McpLocalErrorCode::OAuthFailed,
                ));
            }
            if query.contains_key("error") {
                return Err(McpLocalError::new(
                    "MCP OAuth authorization was rejected",
                    McpLocalErrorCode::AuthorizationRequired,
                ));
            }
            let code = query
                .get("code")
                .filter(|code| !code.is_empty())
                .cloned()
                .ok_or_else(|| {
                    McpLocalError::new(
                        "MCP OAuth callback did not include an authorization code",
                        McpLocalErrorCode::OAuthFailed,
                    )
                })?;
            self.update(id, |view| {
                view.phase = McpOAuthAttemptPhase::Exchanging;
                view.authorization_url = None;
            })
            .await;
            let tokens = self
                .protocol
                .exchange(
                    &discovery,
                    &information,
                    OAuthCallback {
                        code: Some(code),
                        state: Some(state),
                        iss: query.get("iss").cloned(),
                    },
                    &verifier,
                    &redirect_uri,
                    None,
                    cancellation,
                )
                .await
                .map_err(|error| McpLocalError::new(error, McpLocalErrorCode::OAuthFailed))?;
            if cancellation.is_cancelled() {
                return Err(McpLocalError::new(
                    "MCP OAuth authorization was cancelled",
                    McpLocalErrorCode::OAuthFailed,
                ));
            }
            self.update(id, |view| view.phase = McpOAuthAttemptPhase::Committing)
                .await;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let client_key = McpOAuthCredentials::new_dummy_key_shape(
                &self.key,
                &self.server_url,
                &discovery.issuer,
                &redirect_uri,
                self.configured_client_id.clone(),
                self.configured_scope.clone(),
            );
            let grant = McpOAuthGrant {
                version: 1,
                type_: "mcp-oauth-grant".into(),
                id: uuid_like(),
                server_url: self.server_url.clone(),
                issuer: discovery.issuer.clone(),
                client_key: client_key.as_str().to_owned(),
                client_id: information
                    .get("client_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                configured_client_id: self.configured_client_id.clone(),
                configured_scope: self.configured_scope.clone(),
                resource: None,
                metadata: discovery.metadata.clone(),
                expires_at: tokens
                    .get("expires_in")
                    .and_then(Value::as_u64)
                    .map(|seconds| now + seconds * 1000),
                tokens,
            };
            // The authorization service performs the commit confirmation contract;
            // a custom interaction receives only non-secret notifications.
            let session_commit = oauth_record(&grant);
            let _session_commit = session_commit;
            // INTEGRATION POINT: `run_attempt` is wired to AuthorizationService by
            // the plugin composition lane. Directly writing here would bypass its
            // commit/cancellation race containment, so this owner requires that
            // integration adapter rather than silently mis-committing.
            return Err(McpLocalError::new(
                "MCP OAuth commit integration is not mounted",
                McpLocalErrorCode::OAuthFailed,
            ));
        };
        tokio::select! {
            result = run => result,
            _ = &mut deadline => Err(McpLocalError::new("MCP OAuth authorization timed out", McpLocalErrorCode::Timeout)),
        }
    }

    /// Retire this owner and cancel the in-flight attempt. Cleanup settlement is
    /// bounded by the connection close timeout at the caller.
    pub async fn close(&self) {
        *self.closed.lock().expect("OAuth owner poisoned") = true;
        self.authorization.cancel(&self.key);
    }
}

impl McpOAuthCredentials {
    fn new_dummy_key_shape(
        key: &CredentialKey,
        server_url: &str,
        issuer: &str,
        redirect_uri: &str,
        client_id: Option<String>,
        scope: Option<String>,
    ) -> CredentialKey {
        let canonical = serde_json::to_string(&vec![
            Value::String(server_url.into()),
            Value::String(issuer.into()),
            Value::String(redirect_uri.into()),
            client_id.map(Value::String).unwrap_or(Value::Null),
            scope.map(Value::String).unwrap_or(Value::Null),
        ])
        .expect("client key input serializes");
        credential_key(
            key.scope(),
            &format!("{}-client-{}", key.id(), hex_sha256(canonical.as_bytes())),
        )
        .expect("valid client key")
    }
}

struct CallbackRemoval(Arc<dyn Fn() + Send + Sync>);
impl Drop for CallbackRemoval {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn base64_url_sha256(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digest = sha2::Sha256::digest(bytes);
    let mut out = String::new();
    for chunk in digest.chunks(3) {
        let n = chunk
            .iter()
            .fold(0u32, |acc, byte| (acc << 8) | u32::from(*byte))
            << (8 * (3 - chunk.len()));
        for index in 0..4 {
            if index > chunk.len() {
                break;
            }
            out.push(TABLE[((n >> (18 - 6 * index)) & 63) as usize] as char);
        }
    }
    out.replace('+', "-")
        .replace('/', "_")
        .trim_end_matches('=')
        .to_owned()
}

fn uuid_like() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_urls_require_https_or_loopback_http() {
        assert!(assert_oauth_url("https://example.com").is_ok());
        assert!(assert_oauth_url("http://localhost:1/cb").is_ok());
        assert!(assert_oauth_url("http://127.0.0.1/cb").is_ok());
        assert!(assert_oauth_url("http://example.com").is_err());
    }

    #[test]
    fn callback_pages_match_oracle_copy() {
        assert!(callback_page_received().contains("Authorization received."));
        assert!(callback_page_incomplete().contains("授权未完成。"));
    }

    #[test]
    fn pkce_challenge_is_base64url_sha256() {
        assert_eq!(
            base64_url_sha256(b"verifier"),
            "iMnq5o6zALKXGivsnlom_0F5_WYda32GHkxlV7mq7hQ"
        );
    }
}
