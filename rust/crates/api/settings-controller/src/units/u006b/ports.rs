//! Narrow cross-lane facades consumed by the settings-controller unit.
//!
//! The settings service (`crates/settings/settings`, unit `u041a`), the
//! credential seam (`crates/credentials/credentials`, unit `u007a`), and the
//! Cordis service locator are owned by other migration units. This module
//! names exactly the operations this controller uses; integration agents
//! adapt the owning implementations to these traits without changing
//! controller behavior.

use super::wire::{CredentialInfo, JsonValue, SettingsApplies, SettingsPathOpView};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

/// Cancellation token used at Host API boundaries while the Typert owner is
/// being ported. It models AbortSignal's synchronous cancellation bit plus an
/// awaitable abort edge.
#[derive(Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Resolves once the token is cancelled; returns immediately if it already is.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        self.notify.notified().await;
    }

    /// A cancellation token that never fires, for callers without a lifetime.
    pub fn never() -> Self {
        Self::default()
    }
}

/// One redacted descriptor as the settings service reports it.
///
/// Mirrors `SettingsDescriptor` in `dsh-settings`. The wire view projection in
/// the controller copies these fields one at a time, exactly as the oracle's
/// `namespaceView` does, so a provider carrying extra facts cannot widen what
/// crosses.
#[derive(Clone, Debug)]
pub struct SettingsDescriptor {
    /// Namespace key (`llm-deepseek`, …).
    pub ns: String,
    /// Whether the UI may generate a page when no custom page exists.
    pub auto_generate: bool,
    /// Serialized schemastery schema envelope.
    pub schema: JsonValue,
    /// Redacted resolved value.
    pub value: JsonValue,
    /// Redacted composition base layer, when one exists.
    pub base: Option<JsonValue>,
    /// Redacted raw user section, when one exists.
    pub user: Option<JsonValue>,
    /// Monotonic revision of the raw entry configuration.
    pub revision: i64,
    /// When the owner applies changes.
    pub applies: SettingsApplies,
    /// Schema-declared secret slots; absent when the provider did not redact.
    pub secrets: Option<Vec<(Vec<String>, bool)>>,
}

/// Facts carried by a stale-write refusal.
///
/// The TypeScript oracle classifies structurally: any thrown value with
/// `code === 'SETTINGS_CONFLICT'`, a string `message`, and numeric `expected`
/// and `actual` is a conflict. Rust cannot reflect on arbitrary errors, so
/// the typed seam makes the same distinction explicit in the error variant.
/// Wire-visible behavior is identical.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsConflictFacts {
    /// The provider's own message, shown verbatim on configuration surfaces.
    pub message: String,
    /// The revision the write expected.
    pub expected: i64,
    /// The revision the namespace actually stands at.
    pub actual: i64,
}

/// One settings-seam write refusal, as the controller classifies it.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsWriteError {
    /// The stored revision moved after the caller read it.
    Conflict(SettingsConflictFacts),
    /// Every other provider refusal; the message is the provider's own.
    Rejected(String),
}

impl std::fmt::Display for SettingsWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(facts) => f.write_str(&facts.message),
            Self::Rejected(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for SettingsWriteError {}

/// The settings service as this controller consumes it.
///
/// Mirrors `SettingsForms` in `dsh-settings`: every read is already redacted
/// (the controller never requests anything else), writes carry the caller's
/// expected revision, and `prepare_document` materializes the provider-owned
/// settings document for the native editor.
///
/// Error channels are message strings because only the message ever crosses
/// the wire; the conflict/non-conflict distinction is typed on writes.
#[async_trait]
pub trait SettingsFormsPort: Send + Sync {
    /// Whether the profile accepts writes.
    fn writable(&self) -> bool;
    /// Every registered namespace, read under `redactSecrets: true`.
    fn describe_redacted(&self) -> Vec<SettingsDescriptor>;
    /// Merge a patch into one namespace's stored user section.
    async fn update(
        &self,
        ns: &str,
        patch: serde_json::Map<String, Value>,
        expected_revision: Option<i64>,
    ) -> Result<(), SettingsWriteError>;
    /// Replace one namespace's stored user section wholesale.
    async fn replace(
        &self,
        ns: &str,
        section: serde_json::Map<String, Value>,
        expected_revision: Option<i64>,
    ) -> Result<(), SettingsWriteError>;
    /// Apply path-addressed edits to one namespace's user section.
    async fn mutate(
        &self,
        ns: &str,
        ops: Vec<SettingsPathOpView>,
        expected_revision: Option<i64>,
    ) -> Result<(), SettingsWriteError>;
    /// Materialize the provider-owned settings document and answer its path.
    ///
    /// The error channel carries the failure message only, matching how the
    /// oracle stringifies whatever the seam throws.
    async fn prepare_document(&self) -> Result<String, String>;
}

/// The credential provider as this controller consumes it.
///
/// Mirrors `CredentialProvider` in `dsh-credentials` restricted to the three
/// operations the Remote namespace uses. The error channel carries the
/// failure message only: the oracle forwards `error.message` (or stringifies
/// a non-Error throw) and nothing else, and the details object names only the
/// reference — never the value.
#[async_trait]
pub trait CredentialProviderPort: Send + Sync {
    /// Configuration facts for one reference.
    async fn describe(&self, reference: &str) -> Result<CredentialInfo, String>;
    /// Store one value under one reference.
    async fn set(&self, reference: &str, value: &str) -> Result<(), String>;
    /// Remove one reference.
    async fn unset(&self, reference: &str) -> Result<(), String>;
}

/// Lazy service resolution as `ctx.get` provides it in the oracle.
///
/// Lookup happens per invocation, not at construction, so a provider mounted
/// after the controller still serves calls — and a missing provider yields
/// the namespace's actionable configuration error at invocation time rather
/// than a construction failure. Integration adapts the Cordis context port to
/// this trait.
pub trait HostServiceLocator: Send + Sync {
    /// The mounted settings provider, when one exists.
    fn settings(&self) -> Option<Arc<dyn SettingsFormsPort>>;
    /// The mounted credential provider, when one exists.
    fn credentials(&self) -> Option<Arc<dyn CredentialProviderPort>>;
}

/// Simple locator for tests and early integration: both providers optional,
/// swappable behind interior mutability if the caller shares the arcs.
#[derive(Default)]
pub struct StaticServiceLocator {
    pub settings: Option<Arc<dyn SettingsFormsPort>>,
    pub credentials: Option<Arc<dyn CredentialProviderPort>>,
}

impl HostServiceLocator for StaticServiceLocator {
    fn settings(&self) -> Option<Arc<dyn SettingsFormsPort>> {
        self.settings.clone()
    }

    fn credentials(&self) -> Option<Arc<dyn CredentialProviderPort>> {
        self.credentials.clone()
    }
}

/// The text-editor integration used to open the settings document.
///
/// Mirrors the `openTextFile` internal of the oracle: Host integrations
/// replace it in tests, production uses the native opener in `opener.rs`.
/// The error channel carries the failure message only, matching how the
/// oracle stringifies the opener failure.
#[async_trait]
pub trait OpenTextFile: Send + Sync {
    /// Open one text document for editing; abort terminates the native command.
    async fn open_text_file(&self, path: &str, signal: CancelToken) -> Result<(), String>;
}
