//! Consumer-facing subagent seam contracts: requests, results, capabilities,
//! and provider traits.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

use dsh_core::events::EventEnvelope;
use dsh_core::ids::SessionId;
use dsh_core::session_header::SessionHeader;
use dsh_llm_llm::units::u085a::types::ContentBlock;
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u021a::cancellation::AbortSignal;

pub use dsh_llm_llm::units::u085a::types::MessageId;

/// Identifies one subagent residency epoch across its lifecycle event pair.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SubagentRunId(pub String);

impl SubagentRunId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SubagentRunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Per-agent model and generation options relevant to delegation. Unknown
/// extension values round-trip through `extra`, matching the merge-extensible TypeScript type.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_depth: Option<u64>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

/// Minimal typed same-process Agent facts consumed by the subagent seam while
/// the complete agent runtime is integrated. Runtime behavior is reached through
/// provider/manager traits; this value supplies the durable session header and
/// immutable options that delegation rules inspect.
#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    pub id: SessionId,
    pub options: AgentOptions,
    pub session_header: SessionHeader,
}

/// Object-rooted JSON Schema subset. The validator that enforces the subset is
/// integration-owned; the seam preserves the schema losslessly.
pub type ObjectJsonSchema = Value;

/// Current concurrency capacity of one subagent tree; observing it reserves no slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentCapacity {
    pub running: u64,
    pub limit: u64,
}

/// One managed child execution and its result delivery policy.
#[derive(Debug, Clone)]
pub struct SubagentActivationSpec {
    pub provider: String,
    pub label: String,
    pub name: Option<String>,
    pub child_id: Option<SessionId>,
    pub signal: AbortSignal,
    pub delivery: ActivationDelivery,
    pub cwd: Option<String>,
    pub agent_preset: Option<String>,
    pub prompt: Vec<ContentBlock>,
    pub parent: Agent,
    pub agent_options: Option<AgentOptions>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub max_depth: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ActivationDelivery {
    Parent,
    Caller,
}

/// Why a subagent run ended. Unknown backend variants are retained losslessly.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SubagentStopReason {
    Completed,
    Aborted,
    Error,
    MaxTokens,
    Refusal,
    Other(String),
}

impl SubagentStopReason {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Completed => "completed",
            Self::Aborted => "aborted",
            Self::Error => "error",
            Self::MaxTokens => "max-tokens",
            Self::Refusal => "refusal",
            Self::Other(value) => value,
        }
    }
}

impl From<&str> for SubagentStopReason {
    fn from(value: &str) -> Self {
        match value {
            "completed" => Self::Completed,
            "aborted" => Self::Aborted,
            "error" => Self::Error,
            "max-tokens" => Self::MaxTokens,
            "refusal" => Self::Refusal,
            other => Self::Other(other.to_owned()),
        }
    }
}

impl Serialize for SubagentStopReason {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        self.as_str().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SubagentStopReason {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from(value.as_str()))
    }
}

/// The terminal outcome of a subagent run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentResult {
    pub output: Vec<ContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    pub stop_reason: SubagentStopReason,
}

pub type BoxedSubagentResultFuture = Pin<
    Box<
        dyn Future<Output = Result<SubagentResult, crate::units::u021a::error::SubagentError>>
            + Send,
    >,
>;
pub type BoxedUnitFuture =
    Pin<Box<dyn Future<Output = Result<(), crate::units::u021a::error::SubagentError>> + Send>>;

/// Backend execution handle owned directly by the activation registry.
pub trait SubagentRun: Send + Sync {
    fn id(&self) -> SessionId;
    /// Terminal child result. Implementations flatten child-level failure into
    /// `stopReason`; only infrastructure faults may return Err.
    fn result(&self) -> BoxedSubagentResultFuture;
    /// Cancel remaining work, reach child quiescence, and release resources. Idempotent.
    fn dispose(&self) -> BoxedUnitFuture;
}

/// A managed execution; disposal addresses this exact activation, never a later resume.
pub trait SubagentActivation: Send + Sync {
    fn child_id(&self) -> SessionId;
    fn name(&self) -> String;
    fn message_id(&self) -> Option<MessageId>;
    fn result(&self) -> BoxedSubagentResultFuture;
    fn dispose(&self) -> BoxedUnitFuture;
}

/// Model-facing names of one live tree member and its direct creator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentMemberNames {
    #[serde(rename = "self")]
    pub self_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// Authority under which one interrupt request is admitted.
#[derive(Debug, Clone)]
pub enum SubagentInterruptAuthority {
    User,
    Ancestor { agent: Agent },
}

/// Options for one model-authored message within a subagent tree.
#[derive(Debug, Clone)]
pub struct SubagentSendMessageOptions {
    pub signal: AbortSignal,
}

/// Observe-only identifying detail for a published subagent run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentRunInfo {
    pub run_id: SubagentRunId,
    pub provider: String,
    pub parent_session_id: SessionId,
    pub id: SessionId,
    pub local: bool,
}

/// Observe-only outcome detail for a settled subagent run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentRunEndInfo {
    #[serde(flatten)]
    pub info: SubagentRunInfo,
    pub stop_reason: SubagentStopReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_assistant_message: Option<Vec<ContentBlock>>,
}

/// Start-time options supported by a registered backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentCapabilities {
    pub agent_options: bool,
    pub agent_preset: bool,
    pub output_schema: bool,
    pub depth_limit: bool,
}

impl SubagentCapabilities {
    pub const NONE: Self = Self {
        agent_options: false,
        agent_preset: false,
        output_schema: false,
        depth_limit: false,
    };
}

/// Task and optional capabilities supplied to a backend.
#[derive(Debug, Clone)]
pub struct SubagentStartRequest {
    pub cwd: Option<String>,
    pub agent_preset: Option<String>,
    pub label: Option<String>,
    pub prompt: Vec<ContentBlock>,
    pub parent: Agent,
    pub signal: AbortSignal,
    pub agent_options: Option<AgentOptions>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub max_depth: Option<u64>,
}

/// Provider-facing request with an absolute directory selected before startup.
#[derive(Debug, Clone)]
pub struct ResolvedSubagentStartRequest {
    pub cwd: String,
    pub inner: SubagentStartRequest,
}

/// Continuable first-activation creation request.
#[derive(Debug, Clone)]
pub struct ContinuableCreateRequest {
    pub cwd: String,
    pub session_id: SessionId,
    pub parent: Agent,
    pub signal: AbortSignal,
}

/// A provider's detached contribution to one continuable child's creation.
#[derive(Debug, Clone, Default)]
pub struct ContinuableCreateSpec {
    pub seed: Option<Vec<EventEnvelope>>,
}

/// Static provider-owned provider/model route defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct AgentRouteDefaults {
    pub provider: String,
    pub model: String,
}

/// One registered transport for running child agents.
#[async_trait]
pub trait SubagentProvider: Send + Sync {
    fn name(&self) -> &str;
    fn capabilities(&self) -> SubagentCapabilities;
    fn inherits_parent_context(&self) -> bool;
    fn agent_route_defaults(&self) -> Option<AgentRouteDefaults> {
        None
    }
    /// Whether this backend implements external execution (`start` in TypeScript).
    fn supports_start(&self) -> bool {
        false
    }
    /// Whether this backend implements local continuable creation (`prepareContinuable`).
    fn supports_prepare_continuable(&self) -> bool {
        false
    }

    /// Establish one external execution. Providers that only prepare continuable
    /// children leave the default unsupported error to the registry.
    async fn start(
        &self,
        _request: ResolvedSubagentStartRequest,
    ) -> Result<Box<dyn SubagentRun>, crate::units::u021a::error::SubagentError> {
        Err(crate::units::u021a::error::SubagentError::new(
            format!(
                "subagent provider \"{}\" does not implement start",
                self.name()
            ),
            crate::units::u021a::error::SubagentErrorCode::UnsupportedCapability,
        ))
    }

    /// Contribute detached creation inputs for a local continuable child.
    async fn prepare_continuable(
        &self,
        _request: ContinuableCreateRequest,
    ) -> Result<ContinuableCreateSpec, crate::units::u021a::error::SubagentError> {
        Err(crate::units::u021a::error::SubagentError::new(
            format!(
                "subagent provider \"{}\" does not implement prepareContinuable",
                self.name()
            ),
            crate::units::u021a::error::SubagentErrorCode::UnsupportedCapability,
        ))
    }
}
