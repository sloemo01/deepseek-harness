//! Native SDK client process with JSON-RPC 2.0 over newline-delimited stdio.

mod process;
mod transport;

pub use process::{SdkConfig, SdkProcess};
pub use transport::{Client, IncomingRequest, Notification, RequestId, SdkError};

pub mod contract;

pub use contract::{
    CommandExecution,
    DEFAULT_INITIALIZE_TIMEOUT_SECONDS,
    DEFAULT_MODEL,
    DEFAULT_PROFILE,
    DEFAULT_PROVIDER,
    DEFAULT_SHUTDOWN_TIMEOUT_SECONDS,
    DeepSeekHarnessConfig,
    JSONRPC_VERSION,
    JsonRpcError,
    MAX_SAFE_EVENT_SEQ,
    NotificationQueue,
    ReceiptKind,
    ResumeSessionOptions,
    RunActivity,
    RunResult,
    SdkProtocolError,
    SessionTreeTracker,
    decode_jsonrpc_message,
    default_launch_args,
    error_response_frame,
    final_response,
    finish_reason,
    initialize_params,
    is_command_event,
    is_inbox_receipt,
    notification_frame,
    parse_command_execution,
    request_frame,
    response_frame,
    runtime_environment,
    validate_command_result,
    validate_user_question_answers,
};
