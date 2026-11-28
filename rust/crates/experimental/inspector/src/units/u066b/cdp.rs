//! Realm-neutral Runtime, Console, Source, and Debugger protocol types.
//!
//! Port of `shared/cdp/*`. TypeScript generic handle parameters collapse to
//! `String`: every handle is a branded string on the wire, and branding is
//! phantom-only in the oracle. Optional fields use absent-not-null encoding
//! exactly like the TypeScript object spreads.

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// capabilities.ts
// ---------------------------------------------------------------------------

/// Runtime operations implemented by a realm backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeOperation {
    #[serde(rename = "evaluate")]
    Evaluate,
    #[serde(rename = "get-properties")]
    GetProperties,
    #[serde(rename = "call-function")]
    CallFunction,
    #[serde(rename = "await-promise")]
    AwaitPromise,
    #[serde(rename = "release-object")]
    ReleaseObject,
    #[serde(rename = "release-object-group")]
    ReleaseObjectGroup,
    #[serde(rename = "global-lexical-scope-names")]
    GlobalLexicalScopeNames,
}

/// Console operations implemented by a realm backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsoleOperation {
    #[serde(rename = "events")]
    Events,
    #[serde(rename = "exceptions")]
    Exceptions,
    #[serde(rename = "clear")]
    Clear,
}

/// Source catalog operations implemented by a realm backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceOperation {
    #[serde(rename = "catalog")]
    Catalog,
    #[serde(rename = "content")]
    Content,
    #[serde(rename = "source-map")]
    SourceMap,
}

/// Active debugger operations implemented by a realm backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebuggerOperation {
    #[serde(rename = "breakpoint")]
    Breakpoint,
    #[serde(rename = "pause")]
    Pause,
    #[serde(rename = "resume")]
    Resume,
    #[serde(rename = "step")]
    Step,
    #[serde(rename = "call-frame")]
    CallFrame,
}

/// Complete capability declaration for one inspected realm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectorRealmCapabilities {
    pub runtime: Vec<RuntimeOperation>,
    pub console: Vec<ConsoleOperation>,
    pub sources: Vec<SourceOperation>,
    pub debugger: Vec<DebuggerOperation>,
}

// ---------------------------------------------------------------------------
// errors.ts
// ---------------------------------------------------------------------------

/// One source location in a Runtime exception stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCallFrame {
    pub function_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_key: Option<String>,
    pub url: String,
    pub line_number: f64,
    pub column_number: f64,
}

/// JavaScript stack information independent of a Debugger script id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStackTrace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub call_frames: Vec<RuntimeCallFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Box<RuntimeStackTrace>>,
}

/// JavaScript exception produced while executing one Runtime command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExceptionDetails {
    pub text: String,
    pub line_number: f64,
    pub column_number: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_trace: Option<RuntimeStackTrace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception: Option<RuntimeRemoteObject>,
}

// ---------------------------------------------------------------------------
// remote-object.ts
// ---------------------------------------------------------------------------

/// Runtime value kinds represented by CDP `Runtime.RemoteObject`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeRemoteObjectType {
    #[serde(rename = "object")]
    Object,
    #[serde(rename = "function")]
    Function,
    #[serde(rename = "undefined")]
    Undefined,
    #[serde(rename = "string")]
    String,
    #[serde(rename = "number")]
    Number,
    #[serde(rename = "boolean")]
    Boolean,
    #[serde(rename = "symbol")]
    Symbol,
    #[serde(rename = "bigint")]
    Bigint,
}

/// Runtime object subtype hints understood by Chrome DevTools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeRemoteObjectSubtype {
    #[serde(rename = "array")]
    Array,
    #[serde(rename = "null")]
    Null,
    #[serde(rename = "node")]
    Node,
    #[serde(rename = "regexp")]
    Regexp,
    #[serde(rename = "date")]
    Date,
    #[serde(rename = "map")]
    Map,
    #[serde(rename = "set")]
    Set,
    #[serde(rename = "weakmap")]
    Weakmap,
    #[serde(rename = "weakset")]
    Weakset,
    #[serde(rename = "iterator")]
    Iterator,
    #[serde(rename = "generator")]
    Generator,
    #[serde(rename = "error")]
    Error,
    #[serde(rename = "proxy")]
    Proxy,
    #[serde(rename = "promise")]
    Promise,
    #[serde(rename = "typedarray")]
    Typedarray,
    #[serde(rename = "arraybuffer")]
    Arraybuffer,
    #[serde(rename = "dataview")]
    Dataview,
    #[serde(rename = "webassemblymemory")]
    Webassemblymemory,
    #[serde(rename = "wasmvalue")]
    Wasmvalue,
}

/// Property preview type: a remote object type or the `accessor` marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimePropertyPreviewType {
    #[serde(rename = "object")]
    Object,
    #[serde(rename = "function")]
    Function,
    #[serde(rename = "undefined")]
    Undefined,
    #[serde(rename = "string")]
    String,
    #[serde(rename = "number")]
    Number,
    #[serde(rename = "boolean")]
    Boolean,
    #[serde(rename = "symbol")]
    Symbol,
    #[serde(rename = "bigint")]
    Bigint,
    #[serde(rename = "accessor")]
    Accessor,
}

/// Shallow property rendered inline by DevTools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePropertyPreview {
    pub name: String,
    #[serde(rename = "type")]
    pub preview_type: RuntimePropertyPreviewType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_preview: Option<Box<RuntimeObjectPreview>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<RuntimeRemoteObjectSubtype>,
}

/// Shallow object rendering that never carries a live-object reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeObjectPreview {
    #[serde(rename = "type")]
    pub object_type: RuntimeRemoteObjectType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<RuntimeRemoteObjectSubtype>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub overflow: bool,
    pub properties: Vec<RuntimePropertyPreview>,
}

/// Engine-independent description of one JavaScript value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeRemoteObjectDescriptor {
    #[serde(rename = "type")]
    pub object_type: RuntimeRemoteObjectType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<RuntimeRemoteObjectSubtype>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unserializable_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<RuntimeObjectPreview>,
}

/// Backend-owned reference to a retained object in one realm session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBackendObjectReference {
    pub handle: String,
}

/// Wire-safe identity of one live object; the source generation supplies the
/// realm identity (`shared/cordis/object-reference.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectorObjectReference {
    pub registry_id: String,
    pub handle: String,
}

/// Realm-neutral value plus optional backend and Cordis identities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeRemoteObject {
    pub descriptor: RuntimeRemoteObjectDescriptor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<RuntimeBackendObjectReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_reference: Option<InspectorObjectReference>,
}

// ---------------------------------------------------------------------------
// property.ts
// ---------------------------------------------------------------------------

/// One JavaScript property descriptor returned without invoking accessors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePropertyDescriptor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<RuntimeRemoteObject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub get: Option<RuntimeRemoteObject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<RuntimeRemoteObject>,
    pub configurable: bool,
    pub enumerable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was_thrown: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_own: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<RuntimeRemoteObject>,
}

/// One engine-owned property such as `[[Prototype]]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeInternalPropertyDescriptor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<RuntimeRemoteObject>,
}

/// One engine private property exposed when a backend supports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimePrivatePropertyDescriptor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<RuntimeRemoteObject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub get: Option<RuntimeRemoteObject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<RuntimeRemoteObject>,
}

// ---------------------------------------------------------------------------
// operations.ts
// ---------------------------------------------------------------------------

/// One argument supplied to a function in an inspected realm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum RuntimeCallArgument {
    #[serde(rename = "value")]
    Value { value: Value },
    #[serde(rename = "unserializable")]
    Unserializable { value: String },
    #[serde(rename = "object")]
    Object { handle: String },
    #[serde(rename = "undefined")]
    Undefined,
}

/// Backend-local selector for a native execution context within one realm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum RuntimeExecutionContext {
    #[serde(rename = "numeric")]
    Numeric { id: f64 },
    #[serde(rename = "unique")]
    Unique { id: String },
}

/// Engine-independent evaluation options supported by Runtime backends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeEvaluateRequest {
    pub expression: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<RuntimeExecutionContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_command_line_api: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_by_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_gesture: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub await_promise: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_breaks: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repl_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_unsafe_eval_blocked_by_csp: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throw_on_side_effect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serialization_options: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<f64>,
}

/// Property enumeration request for one backend object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGetPropertiesRequest {
    pub handle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_properties: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessor_properties_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_indexed_properties_only: Option<bool>,
}

/// Function invocation request within one inspected realm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCallFunctionRequest {
    pub function_declaration: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<RuntimeExecutionContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Vec<RuntimeCallArgument>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_by_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_gesture: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub await_promise: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throw_on_side_effect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serialization_options: Option<serde_json::Map<String, Value>>,
}

/// Promise-await request for one retained backend object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeAwaitPromiseRequest {
    pub promise: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_by_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
}

/// Shared result of evaluation, function calls, and promise awaiting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCompletion {
    pub result: RuntimeRemoteObject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception_details: Option<RuntimeExceptionDetails>,
}

/// Shared result of property enumeration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeProperties {
    pub properties: Vec<RuntimePropertyDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_properties: Option<Vec<RuntimeInternalPropertyDescriptor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_properties: Option<Vec<RuntimePrivatePropertyDescriptor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception_details: Option<RuntimeExceptionDetails>,
}

// ---------------------------------------------------------------------------
// console.ts
// ---------------------------------------------------------------------------

/// Console API categories exposed by CDP Runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeConsoleType {
    #[serde(rename = "log")]
    Log,
    #[serde(rename = "debug")]
    Debug,
    #[serde(rename = "info")]
    Info,
    #[serde(rename = "error")]
    Error,
    #[serde(rename = "warning")]
    Warning,
    #[serde(rename = "dir")]
    Dir,
    #[serde(rename = "dirxml")]
    Dirxml,
    #[serde(rename = "table")]
    Table,
    #[serde(rename = "trace")]
    Trace,
    #[serde(rename = "clear")]
    Clear,
    #[serde(rename = "startGroup")]
    StartGroup,
    #[serde(rename = "startGroupCollapsed")]
    StartGroupCollapsed,
    #[serde(rename = "endGroup")]
    EndGroup,
    #[serde(rename = "assert")]
    Assert,
    #[serde(rename = "profile")]
    Profile,
    #[serde(rename = "profileEnd")]
    ProfileEnd,
    #[serde(rename = "count")]
    Count,
    #[serde(rename = "timeEnd")]
    TimeEnd,
}

/// Complete set of Console types accepted by the Host backend
/// (`CONSOLE_TYPES` in `worker/realms/host/console.ts`).
pub const CONSOLE_TYPES: &[RuntimeConsoleType] = &[
    RuntimeConsoleType::Log,
    RuntimeConsoleType::Debug,
    RuntimeConsoleType::Info,
    RuntimeConsoleType::Error,
    RuntimeConsoleType::Warning,
    RuntimeConsoleType::Dir,
    RuntimeConsoleType::Dirxml,
    RuntimeConsoleType::Table,
    RuntimeConsoleType::Trace,
    RuntimeConsoleType::Clear,
    RuntimeConsoleType::StartGroup,
    RuntimeConsoleType::StartGroupCollapsed,
    RuntimeConsoleType::EndGroup,
    RuntimeConsoleType::Assert,
    RuntimeConsoleType::Profile,
    RuntimeConsoleType::ProfileEnd,
    RuntimeConsoleType::Count,
    RuntimeConsoleType::TimeEnd,
];

/// One Console event associated with a single inspected realm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeConsoleEvent {
    #[serde(rename = "type")]
    pub console_type: RuntimeConsoleType,
    pub arguments: Vec<RuntimeRemoteObject>,
    pub timestamp: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_trace: Option<RuntimeStackTrace>,
}

/// One uncaught exception observed in an inspected realm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExceptionEvent {
    pub timestamp: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<f64>,
    pub details: RuntimeExceptionDetails,
}

/// Console-domain event emitted by a realm backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RuntimeConsoleBackendEvent {
    #[serde(rename = "console-api")]
    ConsoleApi { event: RuntimeConsoleEvent },
    #[serde(rename = "exception")]
    Exception { event: RuntimeExceptionEvent },
}

// ---------------------------------------------------------------------------
// debugger.ts
// ---------------------------------------------------------------------------

/// One source location independent of a CDP ScriptId allocation policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDebuggerLocation {
    pub script_key: String,
    pub line_number: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_number: Option<f64>,
}

/// One lexical scope attached to a paused call frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDebuggerScope {
    #[serde(rename = "type")]
    pub scope_type: String,
    pub object: RuntimeRemoteObject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_location: Option<RuntimeDebuggerLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_location: Option<RuntimeDebuggerLocation>,
}

/// One paused JavaScript call frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDebuggerCallFrame {
    pub call_frame_id: String,
    pub function_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_location: Option<RuntimeDebuggerLocation>,
    pub location: RuntimeDebuggerLocation,
    pub url: String,
    pub scope_chain: Vec<RuntimeDebuggerScope>,
    pub this_object: RuntimeRemoteObject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_value: Option<RuntimeRemoteObject>,
}

/// Engine-independent evaluation request for one paused call frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCallFrameEvaluationRequest {
    pub call_frame_id: String,
    pub expression: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDebuggerEnableRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_scripts_cache_size: Option<f64>,
}

/// Optional termination requested while resuming a native debugger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDebuggerResumeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminate_on_resume: Option<bool>,
}

/// Debugger lifecycle notification emitted by a realm backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RuntimeDebuggerEvent {
    #[serde(rename = "paused")]
    Paused {
        #[serde(rename = "callFrames")]
        call_frames: Vec<RuntimeDebuggerCallFrame>,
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
    #[serde(rename = "resumed")]
    Resumed,
    #[serde(rename = "breakpoint-resolved")]
    BreakpointResolved {
        #[serde(rename = "breakpointId")]
        breakpoint_id: String,
        location: RuntimeDebuggerLocation,
    },
}

// ---------------------------------------------------------------------------
// sources.ts
// ---------------------------------------------------------------------------

/// One script visible in a realm's source catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeScript {
    pub script_key: String,
    pub url: String,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_map_url: Option<String>,
    pub start_line: f64,
    pub start_column: f64,
    pub end_line: f64,
    pub end_column: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_context_id: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_module: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn console_type_wire_names() {
        assert_eq!(
            serde_json::to_value(RuntimeConsoleType::StartGroupCollapsed).unwrap(),
            json!("startGroupCollapsed")
        );
        assert_eq!(
            serde_json::to_value(RuntimeConsoleType::Log).unwrap(),
            json!("log")
        );
    }

    #[test]
    fn remote_object_round_trip_with_absent_optional_fields() {
        let object = RuntimeRemoteObject {
            descriptor: RuntimeRemoteObjectDescriptor {
                object_type: RuntimeRemoteObjectType::Number,
                subtype: None,
                class_name: None,
                value: Some(json!(4)),
                unserializable_value: None,
                description: None,
                preview: None,
            },
            object: None,
            semantic_reference: None,
        };
        let wire = serde_json::to_value(&object).unwrap();
        assert_eq!(
            wire,
            json!({ "descriptor": { "type": "number", "value": 4 } })
        );
        let back: RuntimeRemoteObject = serde_json::from_value(wire).unwrap();
        assert_eq!(back, object);
    }

    #[test]
    fn call_argument_tagged_wire_format() {
        let arg = RuntimeCallArgument::Unserializable {
            value: "NaN".into(),
        };
        assert_eq!(
            serde_json::to_value(&arg).unwrap(),
            json!({ "kind": "unserializable", "value": "NaN" })
        );
        assert_eq!(
            serde_json::to_value(&RuntimeCallArgument::Undefined).unwrap(),
            json!({ "kind": "undefined" })
        );
    }

    #[test]
    fn debugger_event_tagged_wire_format() {
        let event = RuntimeDebuggerEvent::Resumed;
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({ "type": "resumed" })
        );
    }
}
