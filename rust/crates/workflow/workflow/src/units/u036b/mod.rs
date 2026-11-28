//! Service Definition for the workflow capability seam. Service Providers
//! execute orchestration scripts; observe-only lifecycle events never expose
//! run control.
//!
//! Rust port of `packages/workflow/workflow/src/index.ts`, `types.ts`, and
//! `runtime-types.ts`.
//!
//! Cross-lane facades: [`WorkflowEngine`] is the service-definition trait the
//! engine provider (`workflow-ptc` lane) implements; lifecycle event payloads
//! are plain data the integration layer emits on `workflow/*` cordis events.

use dsh_prelude::{async_trait, serde, serde_json};

/// Machine-routable workflow failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// Exact wire spelling.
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
}

/// Typed error for workflow-seam failures. `fatal` drives the combinator
/// discipline: `parallel()`/`pipeline()` re-throw a fatal error and reserve
/// the per-item `null` for child-run failures and ordinary in-stage script
/// errors.
#[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct WorkflowError {
    pub message: String,
    pub code: WorkflowErrorCode,
    /// Whether combinators must propagate this error instead of nulling the
    /// item.
    pub fatal: bool,
}

impl WorkflowError {
    pub fn new(message: impl Into<String>, code: WorkflowErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            fatal: true,
        }
    }

    pub fn nonfatal(message: impl Into<String>, code: WorkflowErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            fatal: false,
        }
    }
}

/// Whether combinators must re-throw `error` instead of mapping the item to
/// `null`.
pub fn is_fatal_workflow_error(error: &WorkflowError) -> bool {
    error.fatal
}

/// Identifies one workflow run.
pub type WorkflowRunId = String;

/// One phase declared in a script's `meta.phases` (progress vocabulary
/// only).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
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

/// The script's identity block, validated by the engine before the body
/// runs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowMeta {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<WorkflowPhase>>,
}

/// Why a run settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// The outcome resolved by a live workflow run.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowResult {
    pub value: serde_json::Value,
    pub stop_reason: WorkflowStopReason,
    pub error: Option<String>,
    pub error_code: Option<WorkflowErrorCode>,
    pub agents_started: u64,
}

/// Identifying detail for a run, carried by every `workflow/*` event.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowRunInfo {
    pub id: WorkflowRunId,
    pub meta: WorkflowMeta,
}

/// One `agent()` call's identity within a run.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowAgentInfo {
    pub seq: u64,
    pub label: String,
    pub phase: Option<String>,
    pub child_id: String,
}

/// How one `agent()` call settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowAgentOutcome {
    Completed,
    Failed,
    Cancelled,
}

impl WorkflowAgentOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One `agent()` call's settlement.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowAgentEndInfo {
    pub seq: u64,
    pub label: String,
    pub phase: Option<String>,
    pub child_id: String,
    pub outcome: WorkflowAgentOutcome,
}

/// A settled run's outcome as event data: the result minus `value`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowResultInfo {
    pub stop_reason: WorkflowStopReason,
    pub error: Option<String>,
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

/// What a caller asks for when starting a workflow run.
pub struct WorkflowStartRequest {
    pub script: String,
    pub meta: WorkflowMeta,
    pub args: Option<serde_json::Value>,
    pub subagent_provider: Option<String>,
    pub max_total_agents: Option<u64>,
    /// Parent agent identity on whose behalf the run executes.
    pub parent_id: String,
}

/// Holder-owned live workflow. `result` never rejects; consumers may cancel
/// and must call idempotent `dispose` to await script and child quiescence.
#[async_trait]
pub trait WorkflowRun: Send + Sync {
    fn id(&self) -> &WorkflowRunId;
    fn meta(&self) -> &WorkflowMeta;
    /// Await settlement; never errors — failure data is in the result.
    async fn result(&self) -> WorkflowResult;
    /// Cancel the run and its children.
    fn cancel(&self, reason: Option<&str>);
    /// Cancel if needed and await script and child cleanup.
    async fn dispose(&self);
}

/// The full set of `workflow/*` event names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowEventName {
    Start,
    Phase,
    Log,
    AgentStart,
    AgentEnd,
    End,
}

impl WorkflowEventName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "workflow/start",
            Self::Phase => "workflow/phase",
            Self::Log => "workflow/log",
            Self::AgentStart => "workflow/agent-start",
            Self::AgentEnd => "workflow/agent-end",
            Self::End => "workflow/end",
        }
    }
}

/// Workflow Service Definition contract. Invalid requests throw before
/// publication; a live run is holder-owned, its result never rejects, and
/// disposal waits for script and child cleanup. Lifecycle listener failures
/// are contained, and `workflow/end` fires exactly once as the result
/// settles.
pub trait WorkflowEngine: Send + Sync {
    /// Parse and execute a workflow script.
    fn start(
        &self,
        request: WorkflowStartRequest,
    ) -> Result<std::sync::Arc<dyn WorkflowRun>, WorkflowError>;
}

/// Render any thrown value without violating listener containment.
pub fn render_listener_error(error: &dyn std::fmt::Display) -> String {
    format!("{error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_have_exact_wire_spellings() {
        assert_eq!(WorkflowErrorCode::ScriptParse.as_str(), "SCRIPT_PARSE");
        assert_eq!(WorkflowErrorCode::RunFailed.as_str(), "RUN_FAILED");
        assert_eq!(WorkflowErrorCode::Cancelled.as_str(), "CANCELLED");
    }

    #[test]
    fn fatal_defaults_true() {
        assert!(is_fatal_workflow_error(&WorkflowError::new(
            "x",
            WorkflowErrorCode::AgentCap
        )));
        assert!(!is_fatal_workflow_error(&WorkflowError::nonfatal(
            "x",
            WorkflowErrorCode::AgentCap
        )));
    }

    #[test]
    fn result_info_drops_value() {
        let result = WorkflowResult {
            value: serde_json::json!({"big": "value"}),
            stop_reason: WorkflowStopReason::Completed,
            error: None,
            error_code: None,
            agents_started: 3,
        };
        let info = WorkflowResultInfo::from(&result);
        assert_eq!(info.stop_reason, WorkflowStopReason::Completed);
        assert_eq!(info.agents_started, 3);
    }
}
