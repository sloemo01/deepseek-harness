//! Migration unit `u038c`: `packages/workflow/workflow-ptc`.
//!
//! The unit implements the workflow-PTC protocol and orchestration in native
//! Rust. JavaScript remains data at the PTC boundary because workflow scripts
//! are JavaScript by contract; the evaluator itself is a narrow integration
//! seam (`WorkflowScript`/`WorkflowExecutionFactory`), while validation,
//! lifecycle, progress ordering, cancellation, child ownership, schema/meta
//! handling, result materialization, and event semantics are implemented here.

pub mod cancellation;
pub mod engine;
pub mod guest;
pub mod guest_source;
pub mod host;
pub mod meta;
pub mod realm;
pub mod runtime;
pub mod schema;
pub mod types;

pub use cancellation::CancellationToken;
pub use engine::{
    Config, PtcWorkflowEngine, ResolvedConfig, WorkflowEventSink, WorkflowSandboxPolicy,
    WorkflowStartRequest, assert_body_parses, has_meta_statement, resolve_max_total_agents,
    resolve_subagent_provider,
};
pub use guest::{ProgressPump, WorkflowExecutionFactory, WorkflowGuestHost, run_workflow_guest};
pub use guest_source::WORKFLOW_GUEST_SOURCE;
pub use host::{
    ParentAgent, PtcBindingFunction, PtcBindingNamespace, PtcProgramFormat, PtcRunError,
    PtcRunOutcome, PtcRunSpec, PtcWorkflowRun, SandboxExecutionPolicy, SubagentActivation,
    SubagentAgentOptions, SubagentResult, SubagentStartRequest, WorkflowPtcRuntime,
    WorkflowSubagentRuntime, WorkflowWorkingDirectory, child_request, encode_uri_component,
    guest_url, progress_batch, workflow_program, workflow_program_for_format, workflow_result,
};
pub use meta::validate_meta;
pub use realm::{
    MaterializeError, materialize_from_realm, materialize_json, render_thrown, render_thrown_value,
};
pub use runtime::{
    AgentOptions, ChildHandle, ChildPort, ClosureScript, ExecutionObserver, NoopExecutionObserver,
    SharedChildResult, WorkflowExecution, WorkflowScript, default_label,
};
pub use schema::{JsonSchemaError, assert_object_json_schema, assert_supported_json_schema};
pub use types::{
    ChildResult, ChildStartRequest, ScriptFailure, SessionId, StartedWorkflowChild, WorkerInit,
    WorkerLimits, WorkflowAgentEndInfo, WorkflowAgentInfo, WorkflowAgentOutcome,
    WorkflowChildRequest, WorkflowError, WorkflowErrorCode, WorkflowMeta, WorkflowPhase,
    WorkflowProgress, WorkflowResult, WorkflowResultInfo, WorkflowRunId, WorkflowRunInfo,
    WorkflowStopReason, extract_text_content, is_fatal_workflow_error,
};
