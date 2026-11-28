//! Core tool schema DSL, presentation vocabulary, and staged execution pipeline.
//!
//! Ported from `packages/core/tools/src/{presentation,schema,pipeline}.ts`.
//! The module is intentionally self-contained behind JSON-valued opaque
//! boundaries while preserving the oracle's wire shapes and result semantics.

pub mod batch;
pub mod contracts;
pub mod pipeline;
pub mod presentation;
pub mod schema;

pub use batch::{
    ToolBatchError, ToolBatchExecutionError, ToolBatchInput, ToolBatchLog, ToolBatchResult,
    ToolCallResult, execute_tool_batch,
};
pub use contracts::{
    APPROVAL_CANCELLED, APPROVAL_ERROR_NAME, APPROVAL_REJECTED, APPROVAL_UNAVAILABLE,
    ApprovalOutcome, BoxFuture, ContentBlock, ExecuteFn, FinalizeContentFn, HarnessError,
    IsConcurrencySafeFn, JsonValue, PostToolDecision, PreToolDecision, PresentCallFn,
    PresentResultFn, PresentationMetaFn, ProjectContentFn, RUN_CODE_NAME, RenderFn,
    ResolvedToolSet, TOOL_ABORTED, TOOL_ABORTED_BEFORE_DISPATCH, TOOL_CONTEXT_UNAVAILABLE,
    ToolArgsError, ToolCallBlock, ToolContextUnavailableError, ToolDefinition, ToolErrorInfo,
    ToolExecutionInput, ToolExecutionMode, ToolExecutionResult, ToolExecutionToken, ToolFailure,
    ToolGuardDenial, ToolOutputDefinition, ToolResult, ToolRunContext, ToolSchema, ToolSignal,
    UserMessage, tool_args_error, tool_not_found_error, tool_output_error,
};
pub use pipeline::{
    ApprovalRequest, ApprovalService, ExecuteListener, ExecuteOutput, Next, PostExecuteInput,
    PostExecuteListener, PostExecuteOutput, PreExecuteListener, PreExecuteOutput,
    ScheduledToolDispatch, ScheduledToolPreparation, ToolExecutionPipeline, ToolExecutionSource,
    ToolGuard, ToolResultObserver, WaterfallListener, tool_aborted_before_dispatch_result,
    tool_aborted_result, tool_error_message, tool_error_result,
};
pub use presentation::{
    DiffCallView, DiffResultView, FileDiff, FileLocation, GenericCallView, GenericResultView,
    ReadFileLine, ReadResultView, SearchFileMatches, SearchLineMatch, SearchMatchesResultView,
    SearchPathsResultView, SearchResultView, TerminalCallView, TerminalResultView, ToolCallKind,
    ToolCallView, ToolResultView, WebFetchResultView, WebResultView, WebSearchResultView,
    WebSource,
};
pub use schema::{
    DefineToolOptions, define_tool, parameter_schema_spec_to_json_schema, project_tool_schema,
    validate_args, value_schema_spec_to_json_schema,
};
