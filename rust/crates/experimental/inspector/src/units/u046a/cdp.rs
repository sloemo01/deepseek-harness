//! Realm-neutral Runtime, Console, Source, Debugger, and Client command protocol types.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

use super::cordis::InspectorObjectReference;
use super::ids::{
    ClientRemoteObjectHandle, ClientRuntimeRequestId, ClientRuntimeSessionId,
    InspectorSourceGeneration, InspectorSourceId, RuntimeBackendObjectHandle, RuntimeScriptKey,
};

/// Current Inspector wire version. Pre-release peers reject every other version.
pub const INSPECTOR_PROTOCOL_VERSION: u64 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeRemoteObjectType {
    Object,
    Function,
    Undefined,
    String,
    Number,
    Boolean,
    Symbol,
    Bigint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeRemoteObjectSubtype {
    Array,
    Null,
    Node,
    Regexp,
    Date,
    Map,
    Set,
    Weakmap,
    Weakset,
    Iterator,
    Generator,
    Error,
    Proxy,
    Promise,
    Typedarray,
    Arraybuffer,
    Dataview,
    Webassemblymemory,
    Wasmvalue,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimePropertyPreview {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: RuntimePropertyPreviewType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_preview: Option<Box<RuntimeObjectPreview>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<RuntimeRemoteObjectSubtype>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimePropertyPreviewType {
    Object,
    Function,
    Undefined,
    String,
    Number,
    Boolean,
    Symbol,
    Bigint,
    Accessor,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeObjectPreview {
    #[serde(rename = "type")]
    pub kind: RuntimeRemoteObjectType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<RuntimeRemoteObjectSubtype>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub overflow: bool,
    pub properties: Vec<RuntimePropertyPreview>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeRemoteObjectDescriptor {
    #[serde(rename = "type")]
    pub kind: RuntimeRemoteObjectType,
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeBackendObjectReference<H = RuntimeBackendObjectHandle> {
    pub handle: H,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeRemoteObject<H = RuntimeBackendObjectHandle> {
    pub descriptor: RuntimeRemoteObjectDescriptor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<RuntimeBackendObjectReference<H>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_reference: Option<InspectorObjectReference>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimePropertyDescriptor<H = RuntimeBackendObjectHandle> {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<RuntimeRemoteObject<H>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub get: Option<RuntimeRemoteObject<H>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<RuntimeRemoteObject<H>>,
    pub configurable: bool,
    pub enumerable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was_thrown: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_own: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<RuntimeRemoteObject<H>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeInternalPropertyDescriptor<H = RuntimeBackendObjectHandle> {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<RuntimeRemoteObject<H>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimePrivatePropertyDescriptor<H = RuntimeBackendObjectHandle> {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<RuntimeRemoteObject<H>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub get: Option<RuntimeRemoteObject<H>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<RuntimeRemoteObject<H>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeCallFrame {
    pub function_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_key: Option<RuntimeScriptKey>,
    pub url: String,
    pub line_number: u64,
    pub column_number: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeStackTrace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub call_frames: Vec<RuntimeCallFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Box<RuntimeStackTrace>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeExceptionDetails<H = RuntimeBackendObjectHandle> {
    pub text: String,
    pub line_number: u64,
    pub column_number: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_trace: Option<RuntimeStackTrace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception: Option<RuntimeRemoteObject<H>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub enum RuntimeCallArgument<H = RuntimeBackendObjectHandle> {
    Value { value: Value },
    Unserializable { value: String },
    Object { handle: H },
    Undefined,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RuntimeExecutionContext {
    Numeric { id: u64 },
    Unique { id: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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
    pub serialization_options: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<f64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeGetPropertiesRequest<H = RuntimeBackendObjectHandle> {
    pub handle: H,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_properties: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessor_properties_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_indexed_properties_only: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeCallFunctionRequest<H = RuntimeBackendObjectHandle> {
    pub function_declaration: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<RuntimeExecutionContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<H>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Vec<RuntimeCallArgument<H>>>,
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
    pub serialization_options: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeAwaitPromiseRequest<H = RuntimeBackendObjectHandle> {
    pub promise: H,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_by_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate_preview: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeCompletion<H = RuntimeBackendObjectHandle> {
    pub result: RuntimeRemoteObject<H>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception_details: Option<RuntimeExceptionDetails<H>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeProperties<H = RuntimeBackendObjectHandle> {
    pub properties: Vec<RuntimePropertyDescriptor<H>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_properties: Option<Vec<RuntimeInternalPropertyDescriptor<H>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_properties: Option<Vec<RuntimePrivatePropertyDescriptor<H>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception_details: Option<RuntimeExceptionDetails<H>>,
}

pub type ClientRuntimeRemoteObject = RuntimeRemoteObject<ClientRemoteObjectHandle>;
pub type ClientRuntimePropertyDescriptor = RuntimePropertyDescriptor<ClientRemoteObjectHandle>;
pub type ClientRuntimeInternalPropertyDescriptor =
    RuntimeInternalPropertyDescriptor<ClientRemoteObjectHandle>;
pub type ClientRuntimeExceptionDetails = RuntimeExceptionDetails<ClientRemoteObjectHandle>;
pub type ClientRuntimeCompletion = RuntimeCompletion<ClientRemoteObjectHandle>;

/// Closed command set implemented by the Client Runtime transport.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum ClientRuntimeCommand {
    Evaluate {
        #[serde(flatten)]
        request: RuntimeEvaluateRequest,
    },
    #[serde(rename = "get-properties")]
    GetProperties {
        #[serde(flatten)]
        request: RuntimeGetPropertiesRequest<ClientRemoteObjectHandle>,
    },
    #[serde(rename = "call-function")]
    CallFunction {
        #[serde(flatten)]
        request: RuntimeCallFunctionRequest<ClientRemoteObjectHandle>,
    },
    #[serde(rename = "await-promise")]
    AwaitPromise {
        #[serde(flatten)]
        request: RuntimeAwaitPromiseRequest<ClientRemoteObjectHandle>,
    },
    #[serde(rename = "release-object")]
    ReleaseObject { handle: ClientRemoteObjectHandle },
    #[serde(rename = "release-object-group")]
    ReleaseObjectGroup {
        #[serde(rename = "objectGroup")]
        object_group: String,
    },
    #[serde(rename = "global-lexical-scope-names")]
    GlobalLexicalScopeNames,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum ClientRuntimeResult {
    Evaluate {
        completion: ClientRuntimeCompletion,
    },
    #[serde(rename = "get-properties")]
    GetProperties {
        properties: Vec<ClientRuntimePropertyDescriptor>,
        #[serde(
            rename = "internalProperties",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        internal_properties: Option<Vec<ClientRuntimeInternalPropertyDescriptor>>,
        #[serde(
            rename = "exceptionDetails",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        exception_details: Option<ClientRuntimeExceptionDetails>,
    },
    #[serde(rename = "call-function")]
    CallFunction {
        completion: ClientRuntimeCompletion,
    },
    #[serde(rename = "await-promise")]
    AwaitPromise {
        completion: ClientRuntimeCompletion,
    },
    #[serde(rename = "release-object")]
    ReleaseObject,
    #[serde(rename = "release-object-group")]
    ReleaseObjectGroup,
    #[serde(rename = "global-lexical-scope-names")]
    GlobalLexicalScopeNames {
        names: Vec<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientRuntimeErrorCode {
    InvalidRequest,
    ObjectNotFound,
    Unsupported,
    Timeout,
    ResultTooLarge,
    InternalError,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientRuntimeError {
    pub code: ClientRuntimeErrorCode,
    pub message: String,
}

/// Source capability that permits synthetic Runtime execution contexts.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "client-runtime", deny_unknown_fields)]
pub struct ClientRuntimeCapability {
    pub origin: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum ClientRuntimeFrame {
    #[serde(rename = "client-runtime/request")]
    Request {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "sessionId")]
        session_id: ClientRuntimeSessionId,
        #[serde(rename = "requestId")]
        request_id: ClientRuntimeRequestId,
        command: ClientRuntimeCommand,
    },
    #[serde(rename = "client-runtime/cancel")]
    Cancel {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "sessionId")]
        session_id: ClientRuntimeSessionId,
        #[serde(rename = "requestId")]
        request_id: ClientRuntimeRequestId,
    },
    #[serde(rename = "client-runtime/response")]
    Response {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "sessionId")]
        session_id: ClientRuntimeSessionId,
        #[serde(rename = "requestId")]
        request_id: ClientRuntimeRequestId,
        outcome: ClientRuntimeOutcome,
    },
    #[serde(rename = "client-runtime/response-acknowledged")]
    ResponseAcknowledged {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "sessionId")]
        session_id: ClientRuntimeSessionId,
        #[serde(rename = "requestId")]
        request_id: ClientRuntimeRequestId,
    },
    #[serde(rename = "client-runtime/session-closed")]
    SessionClosed {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "sessionId")]
        session_id: ClientRuntimeSessionId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClientRuntimeOutcome {
    Ok {
        ok: bool,
        result: ClientRuntimeResult,
    },
    Err {
        ok: bool,
        error: ClientRuntimeError,
    },
}

/// One script visible in a realm's source catalog.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeScript {
    pub script_key: RuntimeScriptKey,
    pub url: String,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_map_url: Option<String>,
    pub start_line: u64,
    pub start_column: u64,
    pub end_line: u64,
    pub end_column: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_context_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_module: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
}

/// Console API categories exposed by CDP Runtime.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[serde(bound(deserialize = "H: serde::Deserialize<'de>"))]
pub struct RuntimeConsoleEvent<H = RuntimeBackendObjectHandle> {
    #[serde(rename = "type")]
    pub kind: RuntimeConsoleType,
    pub arguments: Vec<RuntimeRemoteObject<H>>,
    pub timestamp: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_trace: Option<RuntimeStackTrace>,
}
