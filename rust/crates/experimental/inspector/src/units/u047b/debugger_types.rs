//! Realm-neutral Console envelope and Debugger protocol values.
//!
//! The base Inspector vocabulary in `u046a` owns primitive Runtime objects and stack
//! traces. This unit adds the composite values used by active debugging without
//! changing their exact TypeScript wire shape.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u046a::cdp::{
    RuntimeCompletion, RuntimeExceptionDetails, RuntimeRemoteObject, RuntimeStackTrace,
};
use crate::units::u046a::ids::RuntimeScriptKey;

/// One source location independent of a CDP ScriptId allocation policy.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeDebuggerLocation {
    pub script_key: RuntimeScriptKey,
    pub line_number: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_number: Option<i64>,
}

/// One lexical scope attached to a paused call frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeDebuggerScope<H = crate::units::u046a::ids::RuntimeBackendObjectHandle> {
    #[serde(rename = "type")]
    pub kind: String,
    pub object: RuntimeRemoteObject<H>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_location: Option<RuntimeDebuggerLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_location: Option<RuntimeDebuggerLocation>,
}

/// One paused JavaScript call frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeDebuggerCallFrame<H = crate::units::u046a::ids::RuntimeBackendObjectHandle> {
    pub call_frame_id: String,
    pub function_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_location: Option<RuntimeDebuggerLocation>,
    pub location: RuntimeDebuggerLocation,
    pub url: String,
    pub scope_chain: Vec<RuntimeDebuggerScope<H>>,
    pub this_object: RuntimeRemoteObject<H>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_value: Option<RuntimeRemoteObject<H>>,
}

/// Engine-independent evaluation request for one paused call frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeCallFrameEvaluationRequest {
    pub call_frame_id: String,
    pub expression: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_group: Option<String>,
    #[serde(
        rename = "includeCommandLineAPI",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub include_command_line_api: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_by_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throw_on_side_effect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<f64>,
}

/// Optional native script-cache limit requested while enabling Debugger.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeDebuggerEnableRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_scripts_cache_size: Option<f64>,
}

/// Optional termination requested while resuming a native debugger.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeDebuggerResumeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminate_on_resume: Option<bool>,
}

/// Debugger lifecycle notification emitted by a realm backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub enum RuntimeDebuggerEvent<H = crate::units::u046a::ids::RuntimeBackendObjectHandle> {
    Paused {
        #[serde(rename = "callFrames")]
        call_frames: Vec<RuntimeDebuggerCallFrame<H>>,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
        #[serde(
            rename = "hitBreakpoints",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        hit_breakpoints: Option<Vec<String>>,
        #[serde(
            rename = "asyncStackTrace",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        async_stack_trace: Option<RuntimeStackTrace>,
    },
    Resumed,
    #[serde(rename = "breakpoint-resolved")]
    BreakpointResolved {
        #[serde(rename = "breakpointId")]
        breakpoint_id: String,
        location: RuntimeDebuggerLocation,
    },
}

/// Active debugger operation result containing a Runtime value.
pub type RuntimeCallFrameEvaluation<H = crate::units::u046a::ids::RuntimeBackendObjectHandle> =
    RuntimeCompletion<H>;

/// One uncaught exception observed in an inspected realm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeExceptionEvent<H = crate::units::u046a::ids::RuntimeBackendObjectHandle> {
    pub timestamp: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<u64>,
    pub details: RuntimeExceptionDetails<H>,
}

/// Console-domain event emitted by a realm backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub enum RuntimeConsoleBackendEvent<H = crate::units::u046a::ids::RuntimeBackendObjectHandle> {
    #[serde(rename = "console-api")]
    ConsoleApi {
        event: crate::units::u046a::cdp::RuntimeConsoleEvent<H>,
    },
    Exception {
        event: RuntimeExceptionEvent<H>,
    },
}

impl<H> RuntimeConsoleBackendEvent<H> {
    /// Event discriminator used by correlation and subscription routing.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ConsoleApi { .. } => "console-api",
            Self::Exception { .. } => "exception",
        }
    }
}
