//! Types of DeepSeek request authentication. Host-only: an authorization carries a secret, so none of these values
//! crosses a Remote boundary or enters a log.
//!
//! Rust migration of `packages/account/deepseek-auth/src/types.ts`.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

/// A boxed future matching the JavaScript `Promise<void>` return of credential callbacks.
pub type BoxedVoidFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// A way to authenticate a DeepSeek API request: the API key, or the account sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DeepSeekAuthKind {
    /// The API key credential kind (`'api-key'` on the wire).
    ApiKey,
    /// The account sign-in credential kind (`'account'` on the wire).
    Account,
}

impl DeepSeekAuthKind {
    /// The lowercase hyphenated wire spelling used in diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api-key",
            Self::Account => "account",
        }
    }
}

impl fmt::Display for DeepSeekAuthKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which credential pays for an operation: one kind only, or `auto`, which follows the conversation's model route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeepSeekAuthBilling {
    /// Follow the conversation's model route (`'auto'`).
    Auto,
    /// Bill the API key.
    ApiKey,
    /// Bill the account sign-in.
    Account,
}

impl DeepSeekAuthBilling {
    /// The billing a request names when it omits one: `auto` in the TypeScript oracle.
    pub fn auto_or(kind: Option<Self>) -> Self {
        kind.unwrap_or(Self::Auto)
    }
}

/// Request header an API key is sent in: `authorization` as `Bearer <key>`, `x-api-key` as the bare key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeepSeekApiKeyHeader {
    /// `authorization: Bearer <key>`.
    Authorization,
    /// `x-api-key: <key>`.
    XApiKey,
}

impl DeepSeekApiKeyHeader {
    /// The lowercase header name as it appears in the released header set.
    pub fn header_name(self) -> &'static str {
        match self {
            Self::Authorization => "authorization",
            Self::XApiKey => "x-api-key",
        }
    }
}

/// A credential reference: a POSIX shell identifier such as `DEEPSEEK_API_KEY` under which a secret is read.
///
/// Branded equivalent of `CredentialRef` from `@deepseek-ai/dsh-credentials`; see the unit README for the
/// integration point with the credentials crate.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CredentialRef(String);

impl CredentialRef {
    /// Brand a raw string as a reference.
    ///
    /// Mirrors `credentialRef` in the TypeScript credentials package: the name must match
    /// `^[A-Za-z_][A-Za-z0-9_]*$`.
    ///
    /// # Errors
    /// Returns a message naming the required pattern when the value is outside the grammar.
    pub fn new(value: &str) -> Result<Self, CredentialRefError> {
        if is_credential_ref_name(value) {
            Ok(Self(value.to_owned()))
        } else {
            Err(CredentialRefError(value.to_owned()))
        }
    }

    /// The reference as the environment variable name it names.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CredentialRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether a raw string could name a reference at all; mirrors `isCredentialRefName`.
pub fn is_credential_ref_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The failure of [`CredentialRef::new`] for a name outside the reference grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialRefError(String);

impl fmt::Display for CredentialRefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "credential ref \"{}\" must match ^[A-Za-z_][A-Za-z0-9_]*$",
            self.0
        )
    }
}

impl std::error::Error for CredentialRefError {}

/// The deployment the credential of one kind belongs to and, for the API key, where the key is read.
#[derive(Debug, Clone, Default)]
pub struct DeepSeekAuthConnection {
    /// Base URL of the deployment; the credential is sent only to destinations under its origin.
    pub base_url: String,
    /// API key only: the credential reference the key is read under; `DEEPSEEK_API_KEY` when omitted.
    pub reference: Option<CredentialRef>,
    /// API key only: the settings namespace or package name prefixed to the diagnostic of an unusable key; the
    /// request's `consumer` when omitted.
    pub owner: Option<String>,
}

/// Where one request goes: a path appended to the origin of the chosen kind's deployment, or one absolute URL,
/// which a kind serves only when the URL is under the origin of that kind's deployment and embeds no credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepSeekAuthDestination {
    /// A path appended to the origin of the deployment.
    Path(String),
    /// One absolute URL the kind serves only when it is under the deployment's origin and embeds no credentials.
    Url(String),
}

/// One DeepSeek API request that needs authentication.
#[derive(Debug, Clone)]
pub struct DeepSeekAuthRequest {
    /// Name of the requesting plugin, prefixed to the diagnostic of an unusable key whose connection names no owner.
    pub consumer: String,
    /// Kinds the destination API accepts; a kind outside this list is never a candidate.
    pub accepts: Vec<DeepSeekAuthKind>,
    /// Which credential pays; `auto` when omitted.
    pub billing: Option<DeepSeekAuthBilling>,
    /// Provider route of the model request this operation serves; only `auto` billing reads it.
    pub route: Option<String>,
    /// Where the request goes.
    pub destination: DeepSeekAuthDestination,
    /// The caller's own connection of a kind, used in place of the connected or default one: the configuration
    /// generation a model route captured for one request, or a consumer's own endpoint and key.
    pub connections: BTreeMap<DeepSeekAuthKind, DeepSeekAuthConnection>,
    /// Headers an API key is sent in; `authorization` when omitted. The account sign-in chooses its own header.
    pub api_key_headers: Option<Vec<DeepSeekApiKeyHeader>>,
}

/// Invalidate a credential after the destination rejected it with HTTP 401.
///
/// Mirrors the optional `reject()` callback of the TypeScript authorization. The owner contains storage failures:
/// the caller reports the destination's rejection, never a failure of this call.
pub type RejectCallback = Arc<dyn Fn() -> BoxedVoidFuture + Send + Sync + 'static>;

/// The credential of one kind released for one request, ready to send.
pub struct DeepSeekAuthorization {
    /// Kind of the credential.
    pub kind: DeepSeekAuthKind,
    /// Absolute URL the request is sent to.
    pub endpoint: String,
    /// Request headers carrying the credential, in the order the request named them.
    pub headers: Vec<(String, String)>,
    /// API key only: the reference the key was read under, for diagnostics that tell the user where to configure it.
    pub reference: Option<CredentialRef>,
    /// Invalidate this exact credential after the destination rejected it with HTTP 401, so no later request
    /// resends it. Absent for kinds without invalidation.
    pub reject: Option<RejectCallback>,
    /// Aborts when the owner withdraws the credential while requests may carry it, as an account sign-out does. A
    /// consumer ends each request it authenticated with this authorization and reports that end as its own failure,
    /// not as the caller's cancellation. Absent for kinds that are never withdrawn.
    ///
    /// Rust integration note: the TypeScript `AbortSignal` maps to a [`CancellationToken`]; `cancelled()` is the
    /// signal's abort observation.
    pub revoked: Option<CancellationToken>,
}

impl fmt::Debug for DeepSeekAuthorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print header values: they carry the credential.
        f.debug_struct("DeepSeekAuthorization")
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
            .field("reference", &self.reference)
            .field("reject", &self.reject.as_ref().map(|_| "present"))
            .field("revoked", &self.revoked.as_ref().map(|_| "present"))
            .finish()
    }
}
