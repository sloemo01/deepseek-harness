//! Vocabulary types for the PTC execution seam.
//!
//! These types mirror `packages/ptc-runtime/ptc-runtime/src/types.ts`. Paths
//! stay strings because a provider's execution world need not be the local
//! host filesystem.

use dsh_prelude::serde::{self, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::any::Any;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Notify;

use super::values::PtcBindingFunction;

/// A lossless JSON value transferable through the dependency-light service definition.
pub type PtcJsonValue = Value;

/// Opaque durable attachment identifier. Branding is nominal only; construction
/// intentionally performs no runtime validation, matching `dsh-brand`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct AttachmentId(String);

impl AttachmentId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AttachmentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for AttachmentId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for AttachmentId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Raster image formats accepted by the version-one attachment path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum ImageMediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    WebP,
    #[serde(rename = "image/gif")]
    Gif,
}

impl ImageMediaType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::WebP => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

/// Input dimensions after EXIF orientation and before normalization scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Durable, serializable reference to one immutable normalized image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub attachment_id: AttachmentId,
    pub media_type: ImageMediaType,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_dimensions: Option<ImageDimensions>,
}

/// Opaque session identifier carried through sandbox policy.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// File-effect policy mode for confined processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

impl SandboxMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }
}

/// Complete file-effect policy resolved for one execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SandboxExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
}

/// Enforcement completeness reported by a confining backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SandboxEnforcement {
    Full,
    Partial,
}

impl SandboxEnforcement {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Partial => "partial",
        }
    }
}

/// Raw text fragments and inspected images in emission order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type")]
pub enum PtcOutput {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image { attachment: ImageAttachmentRef },
}

/// Source evaluation form, independent of retained program state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum PtcProgramFormat {
    #[serde(rename = "function-body")]
    FunctionBody,
    #[serde(rename = "repl")]
    Repl,
    #[serde(rename = "script")]
    Script,
    #[serde(rename = "scoped-repl")]
    ScopedRepl,
}

impl PtcProgramFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FunctionBody => "function-body",
            Self::Repl => "repl",
            Self::Script => "script",
            Self::ScopedRepl => "scoped-repl",
        }
    }
}

/// Program-visible typed rejection for one binding namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcBindingErrorClass {
    pub name: String,
    pub member_name_property: String,
}

/// Canonical ECMAScript array-index key, excluding `2^32 - 1`.
fn canonical_array_index(key: &str) -> Option<u32> {
    if key.is_empty()
        || key.len() > 10
        || !key.bytes().all(|byte| byte.is_ascii_digit())
        || key.len() > 1 && key.starts_with('0')
    {
        return None;
    }
    match key.parse::<u32>() {
        Ok(value) if value != u32::MAX => Some(value),
        _ => None,
    }
}

/// String-keyed map retaining JavaScript object enumeration and replacement semantics.
///
/// Canonical array-index keys enumerate first in numeric order; all other string
/// keys retain insertion order after them. Replacing an existing key keeps its
/// original position. Enumeration order is observable in JavaScript objects and
/// in the PTC control protocol, so a hash or sorted map would not be behaviorally
/// equivalent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaScriptObjectMap<V> {
    entries: Vec<(String, V)>,
}

impl<V> Default for JavaScriptObjectMap<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<V> JavaScriptObjectMap<V> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: V) -> Option<V> {
        let key = key.into();
        if let Some((_, existing)) = self
            .entries
            .iter_mut()
            .find(|(candidate, _)| candidate.as_str() == key.as_str())
        {
            return Some(std::mem::replace(existing, value));
        }

        if let Some(index) = canonical_array_index(&key) {
            let position = self
                .entries
                .iter()
                .position(|(candidate, _)| match canonical_array_index(candidate) {
                    Some(candidate_index) => candidate_index > index,
                    None => true,
                })
                .unwrap_or(self.entries.len());
            self.entries.insert(position, (key, value));
        } else {
            self.entries.push((key, value));
        }
        None
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.entries
            .iter()
            .find(|(candidate, _)| candidate.as_str() == key)
            .map(|(_, value)| value)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.entries
            .iter_mut()
            .find(|(candidate, _)| candidate.as_str() == key)
            .map(|(_, value)| value)
    }

    pub fn remove(&mut self, key: &str) -> Option<V> {
        let index = self
            .entries
            .iter()
            .position(|(candidate, _)| candidate.as_str() == key)?;
        Some(self.entries.remove(index).1)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, (String, V)> {
        self.entries.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, (String, V)> {
        self.entries.iter_mut()
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, value)| value)
    }
}

impl<V> IntoIterator for JavaScriptObjectMap<V> {
    type Item = (String, V);
    type IntoIter = std::vec::IntoIter<(String, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, V> IntoIterator for &'a JavaScriptObjectMap<V> {
    type Item = &'a (String, V);
    type IntoIter = std::slice::Iter<'a, (String, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl<V> FromIterator<(String, V)> for JavaScriptObjectMap<V> {
    fn from_iter<T: IntoIterator<Item = (String, V)>>(entries: T) -> Self {
        let mut map = Self::new();
        for (key, value) in entries {
            map.insert(key, value);
        }
        map
    }
}

/// A named group of host functions exposed as one program global.
///
/// The map is insertion-ordered because JavaScript object key enumeration is
/// observable to the program and to runtime protocol traffic.
#[derive(Clone)]
pub struct PtcBindingNamespace {
    pub global: String,
    pub functions: JavaScriptObjectMap<PtcBindingFunction>,
    pub error_class: Option<PtcBindingErrorClass>,
}

impl fmt::Debug for PtcBindingNamespace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PtcBindingNamespace")
            .field("global", &self.global)
            .field("functions", &self.functions.keys().collect::<Vec<_>>())
            .field("error_class", &self.error_class)
            .finish()
    }
}

/// Object-identity owner for optional in-memory provider state.
///
/// Cloning this handle preserves identity, while independently constructed
/// handles never share state even when their payloads compare equal.
#[derive(Clone)]
pub struct PtcStateOwner {
    object: Arc<dyn Any + Send + Sync>,
}

impl PtcStateOwner {
    pub fn new<T>(object: T) -> Self
    where
        T: Any + Send + Sync,
    {
        Self {
            object: Arc::new(object),
        }
    }

    pub fn anonymous() -> Self {
        Self::new(())
    }

    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.object, &other.object)
    }

    pub fn downcast_ref<T: Any>(&self) -> Option<&T> {
        self.object.downcast_ref()
    }
}

impl PartialEq for PtcStateOwner {
    fn eq(&self, other: &Self) -> bool {
        self.same(other)
    }
}

impl Eq for PtcStateOwner {}

impl Hash for PtcStateOwner {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let data = Arc::as_ptr(&self.object) as *const ();
        data.hash(state);
    }
}

impl fmt::Debug for PtcStateOwner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PtcStateOwner(<object identity>)")
    }
}

#[derive(Debug, Default)]
struct PtcAbortState {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: Notify,
}

impl PtcAbortState {
    fn abort(&self, reason: String) {
        let mut slot = self.reason.lock().expect("PTC abort reason lock poisoned");
        if self.aborted.load(Ordering::Acquire) {
            return;
        }
        *slot = Some(reason);
        self.aborted.store(true, Ordering::Release);
        drop(slot);
        self.notify.notify_waiters();
    }
}

/// Controller side of the JavaScript `AbortController`/`AbortSignal` pair.
///
/// The first abort wins and keeps its display reason. The no-argument
/// JavaScript abort uses `AbortError: This operation was aborted` in the
/// supported Node runtime, so [`PtcAbortController::abort`] preserves that
/// exact text.
#[derive(Debug, Clone, Default)]
pub struct PtcAbortController {
    state: Arc<PtcAbortState>,
}

impl PtcAbortController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn signal(&self) -> PtcAbortSignal {
        PtcAbortSignal {
            state: self.state.clone(),
        }
    }

    pub fn abort(&self) {
        self.abort_with_reason("AbortError: This operation was aborted");
    }

    pub fn abort_with_reason(&self, reason: impl Into<String>) {
        self.state.abort(reason.into());
    }
}

/// Cancellation signal supplied with a PTC run request.
///
/// Unlike Tokio's combined controller/token, this is a read-only signal: it
/// exposes the synchronous aborted bit, the first display reason, and an async
/// wait, but cannot abort itself.
#[derive(Debug, Clone)]
pub struct PtcAbortSignal {
    state: Arc<PtcAbortState>,
}

impl PtcAbortSignal {
    /// Whether the signal has aborted, matching JavaScript `signal.aborted`.
    pub fn is_aborted(&self) -> bool {
        self.state.aborted.load(Ordering::Acquire)
    }

    /// Tokio-style alias used by migrated provider implementations.
    pub fn is_cancelled(&self) -> bool {
        self.is_aborted()
    }

    /// Display text of the first abort reason, equivalent to `String(signal.reason)`.
    pub fn reason(&self) -> Option<String> {
        self.state
            .reason
            .lock()
            .expect("PTC abort reason lock poisoned")
            .clone()
    }

    /// Resolve once the signal aborts.
    pub async fn aborted(&self) {
        loop {
            let notified = self.state.notify.notified();
            if self.is_aborted() {
                return;
            }
            notified.await;
        }
    }

    /// Tokio-style alias used by migrated provider implementations.
    pub async fn cancelled(&self) {
        self.aborted().await;
    }
}

/// Tri-state request deadline: omission, explicit no-deadline null, or a number.
///
/// JavaScript distinguishes an omitted `timeoutMs` (provider default) from
/// `null` (no deadline). `Option<f64>` cannot retain that distinction, so the
/// request uses this explicit representation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PtcTimeoutMs {
    /// The property was omitted; the provider supplies its default.
    ProviderDefault,
    /// The property was null; run without a deadline.
    NoDeadline,
    /// Elapsed execution budget in milliseconds.
    Budget(f64),
}

impl Default for PtcTimeoutMs {
    fn default() -> Self {
        Self::ProviderDefault
    }
}

impl PtcTimeoutMs {
    pub const fn is_provider_default(self) -> bool {
        matches!(self, Self::ProviderDefault)
    }

    /// Resolve omission against a provider default without applying a cap.
    pub fn or_provider_default(self, default_ms: f64) -> Option<f64> {
        match self {
            Self::ProviderDefault => Some(default_ms),
            Self::NoDeadline => None,
            Self::Budget(ms) => Some(ms),
        }
    }
}

impl Serialize for PtcTimeoutMs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::ProviderDefault | Self::NoDeadline => serializer.serialize_unit(),
            Self::Budget(ms) => serializer.serialize_f64(*ms),
        }
    }
}

impl<'de> Deserialize<'de> for PtcTimeoutMs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TimeoutVisitor;

        impl serde::de::Visitor<'_> for TimeoutVisitor {
            type Value = PtcTimeoutMs;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("null or a timeout in milliseconds")
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(PtcTimeoutMs::NoDeadline)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(PtcTimeoutMs::NoDeadline)
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(PtcTimeoutMs::Budget(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(PtcTimeoutMs::Budget(value as f64))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(PtcTimeoutMs::Budget(value as f64))
            }
        }

        deserializer.deserialize_any(TimeoutVisitor)
    }
}

/// Caller inputs for one program.
#[derive(Clone, Debug)]
pub struct PtcRunRequest {
    pub program: String,
    pub discard_completion: Option<bool>,
    pub state_owner: Option<PtcStateOwner>,
    pub bindings: Vec<PtcBindingNamespace>,
    pub cwd: Option<String>,
    pub timeout_ms: PtcTimeoutMs,
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
    pub signal: Option<PtcAbortSignal>,
}

/// Fully resolved execution inputs. `timeout_ms == None` is the wire-level
/// null value: no deadline. Omission is impossible after resolution.
#[derive(Clone, Debug)]
pub struct PtcRunSpec {
    pub program: String,
    pub discard_completion: Option<bool>,
    pub state_owner: Option<PtcStateOwner>,
    pub bindings: Vec<PtcBindingNamespace>,
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
    pub signal: Option<PtcAbortSignal>,
    pub cwd: String,
    pub timeout_ms: Option<f64>,
}

impl PtcRunSpec {
    /// Complete a request after provider-owned defaulting and validation.
    pub fn resolve(request: PtcRunRequest, cwd: String, timeout_ms: Option<f64>) -> Self {
        Self {
            program: request.program,
            discard_completion: request.discard_completion,
            state_owner: request.state_owner,
            bindings: request.bindings,
            sandbox_policy: request.sandbox_policy,
            signal: request.signal,
            cwd,
            timeout_ms,
        }
    }
}

/// File confinement applied to a program, independently of its terminal outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PtcRunSandbox {
    pub mode: SandboxMode,
    pub denied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcement: Option<SandboxEnforcement>,
}

/// Why a run failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum PtcRunFailureKind {
    Exception,
    Timeout,
    Abort,
    WorkerExit,
    InvalidOutput,
    OutputLimit,
    Protocol,
    SandboxUnavailable,
}

impl PtcRunFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exception => "exception",
            Self::Timeout => "timeout",
            Self::Abort => "abort",
            Self::WorkerExit => "worker-exit",
            Self::InvalidOutput => "invalid-output",
            Self::OutputLimit => "output-limit",
            Self::Protocol => "protocol",
            Self::SandboxUnavailable => "sandbox-unavailable",
        }
    }
}

/// Program failure facts reported as a result field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PtcRunFailure {
    pub kind: PtcRunFailureKind,
    pub message: String,
}

fn deserialize_present_json_value<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

/// The outcome of one run. Program errors are fields, not Rust `Err` values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcRunResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<PtcRunSandbox>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_present_json_value"
    )]
    pub value: Option<PtcJsonValue>,
    pub output: Vec<PtcOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<PtcRunFailure>,
}

impl PtcRunResult {
    pub fn output_only(output: Vec<PtcOutput>) -> Self {
        Self {
            sandbox: None,
            value: None,
            output,
            output_truncated: None,
            error: None,
        }
    }
}
