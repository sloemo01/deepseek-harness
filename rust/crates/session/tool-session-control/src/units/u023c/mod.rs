//! Migration unit `u023c` for `packages/session/tool-session-control`.
//!
//! Native Rust implementation of `session_send_message`: model-facing schema,
//! pure Host presentation, sender-attributed relay-message construction,
//! archive admission, Session-controller activation racing cancellation, and
//! the plugin's narrow cross-lane service facades.

pub mod errors;
pub mod facades;
pub mod message;
pub mod plugin;
pub mod signal;
pub mod tool;

pub use errors::{
    AbortReason, ErrorInfo, RemoteError, SessionControlError, SessionMessageError,
    SessionMessageErrorCode,
};
pub use facades::{
    ResolveAgentFuture, ResolveAgentResult, SessionControlAgent, SessionControllerFacade,
    SessionControllerHandle, ToolExecutionContext, ToolRegistrationHandle, ToolRegistryFacade,
    ToolRegistryHandle, WorkspaceRegistryFacade, WorkspaceRegistryHandle,
};
pub use message::{AgentMessageSource, ContentBlock, RelayUserMessage, create_relay_user_message};
pub use plugin::ToolSessionControlPlugin;
pub use signal::{AbortController, AbortSignal};
pub use tool::{
    GenericCallView, INJECT, NAME, SessionSendMessageArgs, SessionSendMessageOutput,
    SessionSendMessageTool, TOOL_DESCRIPTION, TOOL_NAME, ToolFailure, ToolInvocationFailure,
    ToolInvocationOutcome, ToolInvocationSuccess, output_schema, parameter_schema, parse_arguments,
    present_call, render_output, tool_schema, validate_arguments,
};
