//! Migration unit `u042a`: cooperative tool-call timeout policy.
//!
//! This is the Rust port of `packages/guard/timeout-policy/src/index.ts`. It
//! owns the `TOOL_TIMEOUT` classification and replacement result, implements
//! signal swap/restore around delegated dispatch, and exposes a Cordis plugin
//! over a narrow tool-runtime facade while the canonical Rust tools crate is
//! still being migrated.

mod canonical;
mod policy;
mod signal;
mod types;

pub use canonical::{TimeoutExecuteListener, apply_canonical, canonical_timeout_result};
pub use policy::{
    INJECT, PLUGIN_NAME, TOOL_TIMEOUT, TimeoutPolicyPlugin, ToolDispatchExecution,
    ToolExecutionOutcome, ToolTimeoutLookup, ToolTimeoutRuntime, enforce_timeout,
    tool_timeout_result,
};
pub use signal::{
    CancellationReason, CancellationSignal, Deadline, MAX_TIMER_DELAY_MS, TimeoutDelayError,
    TimeoutReason, any_timeout_of, deadline, render_timeout_ms, timeout_of,
};
pub use types::{
    ToolErrorInfo, ToolExecutionFailure, ToolExecutionResult, ToolExecutionSuccess, ToolFailure,
};
