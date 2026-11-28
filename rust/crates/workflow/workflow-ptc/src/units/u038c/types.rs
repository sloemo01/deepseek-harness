//! Shared workflow wire and execution vocabulary.
//!
//! These types intentionally mirror the TypeScript seam's JSON field names and
//! optionality. Content blocks and JSON Schema nodes remain `serde_json::Value`
//! because both seams are merge/extensible outside this crate's ownership.

use dsh_prelude::serde;
use dsh_prelude::serde_json;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Identifies one workflow run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(transparent)]
pub struct WorkflowRunId(String);

impl WorkflowRunId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for WorkflowRunId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Child session identity minted by the subagent seam.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for SessionId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One phase declared in workflow metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPhase {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The validated, normalized workflow identity block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkflowMeta {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<WorkflowPhase>>,
}

/// Why a workflow run settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStopReason {
    Completed,
    Cancelled,
    Error,
}

impl WorkflowStopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
        }
    }
}

/// Machine-routable workflow failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkflowErrorCode {
    ScriptParse,
    MetaInvalid,
    InvalidArgument,
    UnsupportedOption,
    UnsupportedSchema,
    AgentCap,
    ItemCap,
    AgentStart,
    AgentResult,
    ResultUnserializable,
    Cancelled,
    RunFailed,
}

impl WorkflowErrorCode {
    pub const ALL: &'static [Self] = &[
        Self::ScriptParse,
        Self::MetaInvalid,
        Self::InvalidArgument,
        Self::UnsupportedOption,
        Self::UnsupportedSchema,
        Self::AgentCap,
        Self::ItemCap,
        Self::AgentStart,
        Self::AgentResult,
        Self::ResultUnserializable,
        Self::Cancelled,
        Self::RunFailed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ScriptParse => "SCRIPT_PARSE",
            Self::MetaInvalid => "META_INVALID",
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::UnsupportedOption => "UNSUPPORTED_OPTION",
            Self::UnsupportedSchema => "UNSUPPORTED_SCHEMA",
            Self::AgentCap => "AGENT_CAP",
            Self::ItemCap => "ITEM_CAP",
            Self::AgentStart => "AGENT_START",
            Self::AgentResult => "AGENT_RESULT",
            Self::ResultUnserializable => "RESULT_UNSERIALIZABLE",
            Self::Cancelled => "CANCELLED",
            Self::RunFailed => "RUN_FAILED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|code| code.as_str() == value)
    }
}

impl Display for WorkflowErrorCode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for WorkflowErrorCode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WorkflowErrorCode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("invalid workflow error code"))
    }
}

/// Typed workflow failure. `fatal` preserves the source combinator contract:
/// combinators propagate fatal errors and reserve per-item `null` for ordinary
/// child/stage failures.
#[derive(Debug, Clone)]
pub struct WorkflowError {
    pub message: String,
    pub code: WorkflowErrorCode,
    pub fatal: bool,
    pub cause: Option<String>,
}

impl WorkflowError {
    pub fn new(message: impl Into<String>, code: WorkflowErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            fatal: true,
            cause: None,
        }
    }

    pub fn with_cause(
        message: impl Into<String>,
        code: WorkflowErrorCode,
        cause: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            fatal: true,
            cause: Some(cause.into()),
        }
    }

    pub fn fatal(mut self, fatal: bool) -> Self {
        self.fatal = fatal;
        self
    }
}

impl Display for WorkflowError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for WorkflowError {}

/// Whether a failure must escape a workflow combinator.
pub fn is_fatal_workflow_error(error: &ScriptFailure) -> bool {
    matches!(error, ScriptFailure::Workflow(error) if error.fatal)
}

/// A script-thrown failure at the Rust execution boundary.
///
/// JavaScript can throw arbitrary values. Native integrations preserve the
/// typed workflow case separately so fatality cannot be forged or dissolved.
#[derive(Debug, Clone)]
pub enum ScriptFailure {
    Workflow(WorkflowError),
    Ordinary(String),
}

impl ScriptFailure {
    pub fn ordinary(message: impl Into<String>) -> Self {
        Self::Ordinary(message.into())
    }

    pub fn render(&self) -> String {
        match self {
            Self::Workflow(error) => error.message.clone(),
            Self::Ordinary(message) => message.clone(),
        }
    }
}

impl From<WorkflowError> for ScriptFailure {
    fn from(error: WorkflowError) -> Self {
        Self::Workflow(error)
    }
}

/// The outcome resolved by a live workflow run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkflowResult {
    pub value: Value,
    pub stop_reason: WorkflowStopReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<WorkflowErrorCode>,
    pub agents_started: u64,
}

/// A settled run's outcome without the caller-owned value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkflowResultInfo {
    pub stop_reason: WorkflowStopReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<WorkflowErrorCode>,
    pub agents_started: u64,
}

impl From<&WorkflowResult> for WorkflowResultInfo {
    fn from(result: &WorkflowResult) -> Self {
        Self {
            stop_reason: result.stop_reason,
            error: result.error.clone(),
            error_code: result.error_code,
            agents_started: result.agents_started,
        }
    }
}

/// Identifying detail carried by every workflow lifecycle event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowRunInfo {
    pub id: WorkflowRunId,
    pub meta: WorkflowMeta,
}

/// One `agent()` call's identity within a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkflowAgentInfo {
    pub seq: u64,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    pub child_id: SessionId,
}

/// How one agent call settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum WorkflowAgentOutcome {
    Completed,
    Failed,
    Cancelled,
}

/// One `agent()` call's settlement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowAgentEndInfo {
    #[serde(flatten)]
    pub info: WorkflowAgentInfo,
    pub outcome: WorkflowAgentOutcome,
}

/// Ordinary script limits enforced by guest helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkerLimits {
    pub max_concurrent_agents: u64,
    pub max_total_agents: u64,
    pub max_items_per_call: u64,
    pub sync_timeout_ms: u64,
}

/// The initialization data returned by the host before the script runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkerInit {
    pub meta: WorkflowMeta,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    pub limits: WorkerLimits,
}

/// One child request after guest-side validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ChildStartRequest {
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The JSON projection of a child subagent result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct ChildResult {
    pub output: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    pub stop_reason: String,
}

/// The host-allocated reference to one published child.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct StartedWorkflowChild {
    pub call_id: u64,
    pub child_id: String,
}

/// A callback addressing one child owned by this workflow run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkflowChildRequest {
    pub call_id: u64,
}

/// Progress sent before the guest's terminal result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "type")]
pub enum WorkflowProgress {
    #[serde(rename = "phase")]
    Phase { title: String },
    #[serde(rename = "log")]
    Log { message: String },
    #[serde(rename = "agent-start")]
    AgentStart { info: WorkflowAgentInfo },
    #[serde(rename = "agent-end")]
    AgentEnd { info: WorkflowAgentEndInfo },
}

/// Extract and join only text blocks in content order.
pub fn extract_text_content(content: &[Value]) -> String {
    content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("")
}
