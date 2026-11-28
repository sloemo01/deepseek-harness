//! Narrow integration facades for contracts owned by other migration units.
//!
//! Each trait is the smallest seam this adapter needs. The integration pass binds these traits to
//! the canonical credentials service, webhook runtime, and Cordis/host-webserver implementations.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_prelude::anyhow;
use serde::{Deserialize, Serialize};

use super::types::{ResolvedCredential, VerifiedGitHubWebhookDelivery};

/// A boxed future with a typed output, used by the object-safe facades.
pub type BoxedResultFuture<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'static>>;

/// Credential-reference brand. The grammar is the POSIX shell identifier grammar used by
/// `@deepseek-ai/dsh-credentials`; this local copy is a narrow cross-lane facade for unit `u007`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CredentialRef(String);

impl CredentialRef {
    /// Brand a raw reference after validating the exact oracle grammar.
    pub fn new(value: impl Into<String>) -> Result<Self, CredentialRefError> {
        let value = value.into();
        if is_credential_ref_name(&value) {
            Ok(Self(value))
        } else {
            Err(CredentialRefError(value))
        }
    }

    /// The wrapped reference.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CredentialRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<String> for CredentialRef {
    type Error = CredentialRefError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<CredentialRef> for String {
    fn from(value: CredentialRef) -> Self {
        value.0
    }
}

/// Whether a raw string could name a credential reference at all.
pub fn is_credential_ref_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// The failure of [`CredentialRef::new`] outside the reference grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialRefError(String);

impl fmt::Display for CredentialRefError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "credential ref \"{}\" must match /^[A-Za-z_][A-Za-z0-9_]*$/",
            self.0
        )
    }
}

impl std::error::Error for CredentialRefError {}

/// The credentials service narrowed to the single per-request read performed by this adapter.
///
/// INTEGRATION POINT (`dsh-credentials`, unit `u007`): implement this over the mounted credentials
/// service (or launch environment when the composition has no service). Resolution happens once per
/// HTTP request so secret rotation takes effect immediately. Empty values count as unavailable in
/// the adapter, and store failures propagate as `Err`.
pub trait GitHubCredentialResolver: Send + Sync {
    /// Resolve the current credential behind one reference.
    fn resolve(&self, reference: &CredentialRef) -> BoxedResultFuture<Option<ResolvedCredential>>;
}

/// The provider-neutral webhook runtime narrowed to fire-and-forget dispatch.
///
/// INTEGRATION POINT (`dsh-experimental-webhook`, unit `u070a`): implement this facade with the
/// runtime's synchronous `dispatch` operation. The runtime snapshots and freezes the delivery,
/// starts matching rules, and returns before any rule settles. A closing runtime returns `Err`,
/// which the adapter reports as a 503 without request details.
pub trait GitHubWebhookDispatcher: Send + Sync {
    /// Start every currently matching rule and return before callback settlement.
    fn dispatch(&self, delivery: VerifiedGitHubWebhookDelivery) -> anyhow::Result<()>;
}

/// Diagnostic sink narrowed to non-sensitive warning text.
///
/// INTEGRATION POINT (`cordis` logger): implement over `ctx.logger.warn`. Messages passed by this
/// unit are fixed diagnostic strings and never contain payloads, signatures, or secrets.
pub trait WebhookWarnLogger: Send + Sync {
    /// Emit one warning line.
    fn warn(&self, message: &str);
}

/// Logger facade backed by `tracing`, useful before the Cordis logger bridge exists.
pub struct TracingWebhookLogger;

impl WebhookWarnLogger for TracingWebhookLogger {
    fn warn(&self, message: &str) {
        dsh_prelude::tracing::warn!("{message}");
    }
}

/// Shared logger constructor convenience matching the other Arc-based dependencies.
pub fn tracing_logger() -> Arc<dyn WebhookWarnLogger> {
    Arc::new(TracingWebhookLogger)
}
