//! Rust migration unit `u072b`: canonical tool-definition fixtures for tests.
//!
//! Ported from `packages/test-support/tool-testkit/src/index.ts`. The crate
//! keeps canonical values execution-local, renders content-valued fixtures by
//! identity, and exercises the same staged invocation and model-batch paths as
//! the TypeScript test helpers.

pub mod definition;
pub mod pipeline;
pub mod schema;
pub mod types;

pub use definition::{
    ContentToolFixture, ContentToolFixtureOptions, FixtureToolDefinition,
    define_content_tool_fixture,
};
pub use pipeline::{
    ApprovalServiceHandle, ScheduledToolDispatch, ScheduledToolPreparation,
    ScheduledToolPreparationKind, ToolApprovalOutcome, ToolApprovalRequest, ToolApprovalService,
    ToolExecutionPipeline, ToolTestkitToolsService, ToolsServiceHandle, execute_model_tool_fixture,
    execute_tool_fixture,
};
pub use schema::{
    SchemaError, assert_supported_json_schema, parameter_schema_spec_to_json_schema,
    validate_json_schema_value, value_schema_spec_to_json_schema,
};
pub use types::{
    APPROVAL_SERVICE_KEY, ModelToolFixtureInput, OpaqueAgent, OpaqueResolvedToolSet,
    PostToolDecision, PreToolDecision, TOOLS_SERVICE_KEY, ToolBatchInput, ToolBatchResult,
    ToolCallBlock, ToolCallResult, ToolErrorInfo, ToolExecutionInput, ToolExecutionMode,
    ToolExecutionResult, ToolExecutionToken, ToolFailure, ToolFixtureError, ToolGuardDenial,
    ToolResult, ToolRunContext, tool_aborted_before_dispatch_result, tool_aborted_result,
    tool_error_result,
};
