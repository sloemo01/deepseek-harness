//! Migration unit `u011b`: TypeScript SDK client notification/runtime semantics.
//!
//! Implements the complete `@deepseek-ai/dsh-sdk-client` surface: launch
//! resolution with version checks and source fallback, the EOF → SIGTERM →
//! SIGKILL dispose ladder, the JSON-RPC client owning the runtime subprocess
//! (notification subscriptions, user questions, timeout abandonment, exact
//! diagnostics), and the high-level run API with activity collection.

mod api;
mod client;
mod dispose;
mod fake;
mod launch;
mod types;

pub use api::{
    DeepSeekHarness, HarnessSession, RunOptions, final_response, validated_session_event,
};
pub use client::{
    CommandExecution, CommandExecutionResult, HarnessClient, NotificationSubscription, QueryInput,
    RuntimeRequestHandler, SessionQueryOutcome, compact_json, is_record, normalize_input,
    query_input,
};
pub use dispose::{
    DisposeGraces, DisposePlatform, ExitOutcome, ExitWatch, KillDisposition, RuntimeProcess,
    StdinWriter, dispose_runtime_process,
};
pub use launch::{
    DEFAULT_INITIALIZE_TIMEOUT_MS, DshLaunchResolution, DshNodeLaunch, RuntimeProcessOptions,
    lexical_resolve, resolve_dsh_bin_from_manifests, resolve_dsh_launch,
    resolve_dsh_node_launch_from_manifests,
};
pub use types::{
    DeepSeekHarnessOptions, HarnessClientOptions, HarnessNotification, NotificationFilter,
    RunResult, SdkClientError, UserQuestionContext, UserQuestionHandler,
};
