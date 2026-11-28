//! Narrow native ToolRuntime/scope vocabulary used by the MCP bridge.
//!
//! The Rust core tool runtime is still owned by another migration unit. These
//! types are deliberately small, behavior-exact facades: they carry the values
//! and commit points `tools.ts`/`tool-loading.ts` depend on without copying or
//! replacing the core registry.

use std::collections::HashSet;
use std::fmt::{Display, Formatter};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dsh_attachment_attachment::units::u009a::ImageAttachmentRef;
use serde::Serialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::diagnostic::{McpLocalError, McpToolError};

/// Stable object identity of one tool definition, replacing JS object identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToolIdentity(u64);

impl ToolIdentity {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Canonical model content needed by this bridge. The full LLM vocabulary is
/// merge-extensible; unknown blocks survive losslessly as `Other`.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentBlock {
    Text { text: String },
    Image { attachment: ImageAttachmentRef },
    Other(Value),
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            _ => None,
        }
    }
}

impl Serialize for ContentBlock {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text { text } => serde_json::json!({"type":"text","text":text}),
            Self::Image { attachment } => {
                serde_json::json!({"type":"image","attachment":attachment})
            }
            Self::Other(value) => value.clone(),
        }
        .serialize(serializer)
    }
}

/// Rust cancellation replacement for `AbortSignal` at same-process boundaries.
pub type ToolSignal = CancellationToken;

/// Scope keys are opaque object identities in TypeScript. The live native
/// execution scope owns the same branded identity; scoped registry lookups
/// compare it exactly.
pub type ScopeKey = dsh_core_scope::units::u041a::ScopeKey;

/// Route facts read from the exact execution's agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelRoute {
    pub provider: Option<String>,
    pub model: Option<String>,
}

/// Narrow facade over `Agent`: identity plus the two route lookup layers the
/// image-admission rule reads in order.
pub trait AgentFacade: Send + Sync {
    fn identity(&self) -> ScopeKey;
    /// `agent.session.requestHeader()?.config`, when present.
    fn routed_model(&self) -> ModelRoute {
        ModelRoute::default()
    }
    /// `agent.options` provider/model fallback.
    fn configured_model(&self) -> ModelRoute {
        ModelRoute::default()
    }
}

/// Exact immutable execution identity and cancellation handed to tool bodies.
#[derive(Clone)]
pub struct ToolExecution {
    pub token: u64,
    pub signal: ToolSignal,
    pub agent: Option<Arc<dyn AgentFacade>>,
}

impl ToolExecution {
    pub fn new(signal: ToolSignal, agent: Option<Arc<dyn AgentFacade>>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            token: NEXT.fetch_add(1, Ordering::Relaxed),
            signal,
            agent,
        }
    }
}

/// Normalized pre-projection result consumed by `projectContent`.
pub struct ToolExecutionResult {
    pub value: Value,
    pub content: Vec<ContentBlock>,
    pub is_error: bool,
}

/// Failure type crossing one MCP tool body. Cancellation deliberately remains
/// distinct from `McpToolError`, matching JavaScript's `AbortError` channel.
#[derive(Debug)]
pub enum ToolExecutionError {
    Tool(McpToolError),
    Local(McpLocalError),
    Aborted,
    Message(String),
}

impl Display for ToolExecutionError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tool(error) => Display::fmt(error, f),
            Self::Local(error) => Display::fmt(error, f),
            Self::Aborted => f.write_str("tool call aborted"),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ToolExecutionError {}

impl From<McpToolError> for ToolExecutionError {
    fn from(value: McpToolError) -> Self {
        Self::Tool(value)
    }
}

impl From<McpLocalError> for ToolExecutionError {
    fn from(value: McpLocalError) -> Self {
        Self::Local(value)
    }
}

pub type BoxToolFuture = Pin<Box<dyn Future<Output = Result<Value, ToolExecutionError>> + Send>>;
pub type ExecuteFn = Arc<dyn Fn(Value, ToolExecution) -> BoxToolFuture + Send + Sync>;
pub type RenderFn = Arc<dyn Fn(&Value, &Value) -> Vec<ContentBlock> + Send + Sync>;
pub type ProjectContentFn =
    Arc<dyn Fn(&ToolExecution, &ToolExecutionResult) -> Option<Vec<ContentBlock>> + Send + Sync>;

/// Canonical output contract used after the body returns a JSON value.
#[derive(Clone)]
pub struct ToolOutputDefinition {
    pub schema: Value,
    pub render: RenderFn,
}

/// A registered tool: schema, canonical output declaration, execution, and
/// optional execution-prepared content projection.
#[derive(Clone)]
pub struct ToolDefinition {
    identity: ToolIdentity,
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub output: ToolOutputDefinition,
    pub execute: ExecuteFn,
    pub project_content: Option<ProjectContentFn>,
}

impl ToolDefinition {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: Value,
        output: ToolOutputDefinition,
        execute: ExecuteFn,
        project_content: Option<ProjectContentFn>,
    ) -> Self {
        Self {
            identity: ToolIdentity::next(),
            name: name.into(),
            description: description.into(),
            parameters,
            output,
            execute,
            project_content,
        }
    }

    pub fn same_definition(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

/// One unregister disposer. Implementations must make repeated calls harmless.
pub type ToolDisposer = Arc<dyn Fn() + Send + Sync>;

/// Insertion-ordered public-name → disposer map, preserving JavaScript `Map`
/// iteration semantics for generation disposal and conflict rollback.
#[derive(Default)]
pub struct ToolDisposers {
    entries: Vec<(String, ToolDisposer)>,
}

impl ToolDisposers {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: String, disposer: ToolDisposer) {
        if let Some((_, existing)) = self.entries.iter_mut().find(|(key, _)| *key == name) {
            *existing = disposer;
        } else {
            self.entries.push((name, disposer));
        }
    }

    pub fn values(&self) -> impl Iterator<Item = &ToolDisposer> {
        self.entries.iter().map(|(_, disposer)| disposer)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(key, _)| key.as_str())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Registry seam consumed by tool synchronization and the on-demand loader.
pub trait ToolRegistryFacade: Send + Sync {
    /// Register one definition or fail before making it visible.
    fn register(&self, definition: ToolDefinition) -> Result<ToolDisposer, String>;
    /// Read one definition in an optional scope. `None` is the global view.
    fn get(&self, name: &str, scope: Option<ScopeKey>) -> Option<ToolDefinition>;
}

/// On-demand generation publication seam implemented by `tool_loading`.
pub trait McpToolLoaderFacade: Send + Sync {
    fn name(&self) -> &str;
    /// Publish raw-name → definition rows and return the generation withdrawal.
    fn publish(
        &self,
        tools: std::collections::BTreeMap<String, ToolDefinition>,
    ) -> Result<ToolDisposer, String>;
}

/// Scope facade whose registry is scoped to exactly one agent key.
pub trait ScopeFacade: Send + Sync {
    fn key(&self) -> ScopeKey;
    fn tools(&self) -> Arc<dyn ToolRegistryFacade>;
    /// Release every scoped registration. Implementations make this idempotent.
    fn dispose(&self);
}

/// Logger seam matching the two plugin diagnostic methods used by this oracle.
pub trait McpLogger: Send + Sync {
    fn warn(&self, message: &str);
    fn error(&self, message: &str);
}

/// Small synchronous logger implementation useful in tests and adapters.
pub struct FnLogger {
    pub warn: Arc<dyn Fn(&str) + Send + Sync>,
    pub error: Arc<dyn Fn(&str) + Send + Sync>,
}

impl McpLogger for FnLogger {
    fn warn(&self, message: &str) {
        (self.warn)(message)
    }
    fn error(&self, message: &str) {
        (self.error)(message)
    }
}

/// Deduplicate while preserving first insertion order, matching `new Set` in JS.
pub fn dedup_preserving_order(values: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .iter()
        .filter(|value| seen.insert((*value).clone()))
        .cloned()
        .collect()
}
