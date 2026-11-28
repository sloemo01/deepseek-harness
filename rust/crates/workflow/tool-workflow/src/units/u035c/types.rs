//! Shared workflow-tool data types and error identity.

use std::error::Error;
use std::fmt;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// JSON data carried through the workflow result boundary.
pub type JsonValue = Value;

macro_rules! branded_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(crate = "dsh_prelude::serde")]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Borrow the raw identifier string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

branded_id!(WorkflowRunId, "Identifies one workflow run.");
branded_id!(SessionId, "Identifies one Session.");
branded_id!(JobId, "Identifies one background job.");
branded_id!(ToolCallId, "Identifies one model tool invocation.");

/// One phase declared in a workflow meta block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowPhase {
    /// The phase title; `phase()` calls match it by exact string.
    pub title: String,
    /// Optional one-line phase description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Optional informational provider override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Optional informational model override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The workflow identity block supplied as plain JSON data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowMeta {
    /// Short kebab-case workflow name.
    pub name: String,
    /// One-line description of what the workflow does.
    pub description: String,
    /// Optional guidance on when this workflow applies.
    #[serde(rename = "whenToUse", skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    /// Optional phase declarations matched by `phase()` calls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<WorkflowPhase>>,
}

/// Why a run settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStopReason {
    /// The script ran to its final `return`.
    Completed,
    /// The run was cancelled.
    Cancelled,
    /// The script or engine failed.
    Error,
}

/// How one workflow member settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum WorkflowAgentOutcome {
    /// The child completed cleanly.
    Completed,
    /// The child failed; the script sees `null`.
    Failed,
    /// The run was cancelled before the child completed.
    Cancelled,
}

/// The outcome resolved by a live workflow run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowResult {
    /// The script's materialized return value (`null` when absent).
    pub value: JsonValue,
    /// Why the run settled.
    #[serde(rename = "stopReason")]
    pub stop_reason: WorkflowStopReason,
    /// Failure message for non-completed runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Fatal workflow error code for an `error` run, when one exists.
    #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// How many `agent()` calls the run accepted.
    #[serde(rename = "agentsStarted")]
    pub agents_started: u64,
}

/// Identifying detail for a run, carried by every `workflow/*` event as
/// immutable data rather than the live run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowRunInfo {
    /// The run's id.
    pub id: WorkflowRunId,
    /// The run's validated meta block.
    pub meta: WorkflowMeta,
}

/// One `agent()` call's identity within a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowAgentInfo {
    /// 1-based sequence number of the call within the run.
    pub seq: u64,
    /// Display label.
    pub label: String,
    /// Optional progress phase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Child agent Session id.
    #[serde(rename = "childId")]
    pub child_id: SessionId,
}

/// One `agent()` call's settlement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowAgentEndInfo {
    /// 1-based sequence number of the call within the run.
    pub seq: u64,
    /// Display label.
    pub label: String,
    /// Optional progress phase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Child agent Session id.
    #[serde(rename = "childId")]
    pub child_id: SessionId,
    /// How the call settled.
    pub outcome: WorkflowAgentOutcome,
}

/// Opens one durable top-level workflow run record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolWorkflowRunStartData {
    /// Stable run identity.
    #[serde(rename = "runId")]
    pub run_id: WorkflowRunId,
    /// Display name from the validated meta block.
    pub name: String,
}

/// Records one workflow member after its child Session is published.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolWorkflowAgentStartData {
    /// Stable run identity.
    #[serde(rename = "runId")]
    pub run_id: WorkflowRunId,
    /// Member sequence within the run.
    pub seq: u64,
    /// Display identity.
    pub label: String,
    /// Progress phase, when the engine supplied one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Published child Session.
    #[serde(rename = "childId")]
    pub child_id: SessionId,
}

/// Settles one previously started workflow member.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolWorkflowAgentEndData {
    /// Stable run identity.
    #[serde(rename = "runId")]
    pub run_id: WorkflowRunId,
    /// Member sequence within the run.
    pub seq: u64,
    /// How the member settled.
    pub outcome: WorkflowAgentOutcome,
}

/// Settles one workflow run after its live resources reach quiescence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolWorkflowRunEndData {
    /// Stable run identity.
    #[serde(rename = "runId")]
    pub run_id: WorkflowRunId,
    /// Terminal reason.
    #[serde(rename = "stopReason")]
    pub stop_reason: WorkflowStopReason,
}

/// Deployment config accepted by the TypeScript plugin schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Config {
    /// The model-facing tool name to register.
    #[serde(rename = "toolName", skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Rendered-result ceiling, in UTF-16 code units like the TypeScript cap.
    #[serde(rename = "maxResultChars", skip_serializing_if = "Option::is_none")]
    pub max_result_chars: Option<usize>,
    /// Whether `run_in_background` is exposed and accepted.
    #[serde(
        rename = "enableRunInBackground",
        skip_serializing_if = "Option::is_none"
    )]
    pub enable_run_in_background: Option<bool>,
}

/// Config after the schema's defaults have been applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedConfig {
    /// Model-facing tool name.
    pub tool_name: String,
    /// Rendered-result ceiling in UTF-16 code units.
    pub max_result_chars: usize,
    /// Whether background execution is enabled.
    pub enable_run_in_background: bool,
}

impl Default for ResolvedConfig {
    fn default() -> Self {
        Self {
            tool_name: "workflow".to_string(),
            max_result_chars: 50_000,
            enable_run_in_background: true,
        }
    }
}

impl ResolvedConfig {
    /// Resolve optional deployment fields exactly as the TypeScript config
    /// schema defaults them. `maxResultChars: 0` is a schema violation.
    pub fn resolve(config: &Config) -> Result<Self, String> {
        let max_result_chars = config.max_result_chars.unwrap_or(50_000);
        if max_result_chars == 0 {
            return Err("maxResultChars must be a natural number of at least 1".to_string());
        }
        Ok(Self {
            tool_name: config
                .tool_name
                .clone()
                .unwrap_or_else(|| "workflow".to_string()),
            max_result_chars,
            enable_run_in_background: config.enable_run_in_background.unwrap_or(true),
        })
    }
}

/// Arguments of the model-facing workflow tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowCallArgs {
    /// Plain JavaScript body.
    pub script: String,
    /// Workflow identity as plain JSON data.
    pub meta: WorkflowMeta,
    /// Optional object exposed to the script as the `args` global.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<dsh_prelude::serde_json::Map<String, Value>>,
    /// Whether to register the run as a background job.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_in_background: Option<bool>,
}

/// A coded workflow failure with the TypeScript `WorkflowError` identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowError {
    /// Error message without the tool runtime's `Error: ` rendering prefix.
    pub message: String,
    /// Stable machine-routable code.
    pub code: String,
}

impl WorkflowError {
    /// Construct one coded failure.
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
        }
    }

    /// TypeScript `error.name` identity.
    pub fn name(&self) -> &'static str {
        "WorkflowError"
    }
}

impl fmt::Display for WorkflowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for WorkflowError {}

/// Errors thrown or surfaced by the workflow tool body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowToolError {
    /// Required composition or calling context is unavailable.
    ContextUnavailable {
        /// Missing-context message.
        message: String,
    },
    /// Model-generated arguments violate the tool contract.
    InvalidArgs {
        /// Individual violations in schema-walk order.
        violations: Vec<String>,
    },
    /// The workflow ended with a coded non-completed reason.
    Workflow(WorkflowError),
    /// The calling tool step was cancelled.
    Aborted {
        /// Whether cancellation happened before the tool body dispatched.
        before_dispatch: bool,
    },
    /// The engine or disposal threw an uncategorized failure.
    External {
        /// Original failure message.
        message: String,
    },
}

impl WorkflowToolError {
    /// TypeScript `error.name` identity when the failure has one.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ContextUnavailable { .. } => "ToolContextUnavailableError",
            Self::InvalidArgs { .. } => "ToolArgsError",
            Self::Workflow(error) => error.name(),
            Self::Aborted { .. } => "AbortError",
            Self::External { .. } => "Error",
        }
    }

    /// Stable failure code when the failure has one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::ContextUnavailable { .. } => Some("TOOL_CONTEXT_UNAVAILABLE"),
            Self::InvalidArgs { .. } => Some("INVALID_ARGS"),
            Self::Workflow(error) => Some(&error.code),
            Self::Aborted { before_dispatch } => Some(if *before_dispatch {
                "ABORTED_BEFORE_DISPATCH"
            } else {
                "ABORTED"
            }),
            Self::External { .. } => None,
        }
    }

    /// Message as the tool runtime renders it after `Error: `.
    pub fn message(&self) -> String {
        match self {
            Self::ContextUnavailable { message } | Self::External { message } => message.clone(),
            Self::InvalidArgs { violations } => {
                format!("invalid arguments: {}", violations.join("; "))
            }
            Self::Workflow(error) => error.message.clone(),
            Self::Aborted { before_dispatch } => {
                if *before_dispatch {
                    "tool call aborted before dispatch".to_string()
                } else {
                    "tool call aborted".to_string()
                }
            }
        }
    }
}

impl fmt::Display for WorkflowToolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl Error for WorkflowToolError {}

/// Terminal result supplied by a job producer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobOutcome {
    /// How the job ended.
    pub status: JobOutcomeStatus,
    /// Terminal reason rendered into status lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Exit code for producers that run one process. Workflow outcomes never
    /// set this field, but the shared job vocabulary carries it.
    #[serde(rename = "exitCode", skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<u64>,
    /// One-shot result handed out by the next consuming read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// Terminal job status vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum JobOutcomeStatus {
    /// Finished cleanly.
    Completed,
    /// Cancelled through the registry.
    Killed,
    /// Failed.
    Failed,
}

/// Tool dispatch that created a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobToolCall {
    /// Exact invocation.
    #[serde(rename = "callId")]
    pub call_id: ToolCallId,
    /// Root model-requested invocation owning this execution.
    #[serde(rename = "rootCallId")]
    pub root_call_id: ToolCallId,
}
