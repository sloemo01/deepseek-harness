//! Worker-side CDP protocol handling, validation, scaffold responses, realm
//! lifecycle types, and shared realm helper logic.
//!
//! Port of `worker/cdp/protocol.ts`, `worker/cdp/target.ts`,
//! `worker/cdp/domains/debugger/cdp-params.ts`, `worker/cdp/domains/native.ts`
//! ownership logic, `worker/inspection/realm.ts`, `worker/inspection/cordis-query.ts`,
//! `worker/bridge/session.ts`, `worker/realms/client/scripts.ts`,
//! `worker/realms/client/debugger.ts`, `worker/realms/host/scripts.ts`,
//! `worker/realms/host/values.ts`, and the capability constants of
//! `worker/realms/host/index.ts`.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

use crate::units::u066b::cdp::{
    ConsoleOperation, DebuggerOperation, InspectorRealmCapabilities,
    RuntimeCallFrameEvaluationRequest, RuntimeOperation, SourceOperation,
};
use crate::units::u066b::cordis::CordisRuntimeTreeReader;
use crate::units::u066b::identity::{InspectorProtocolError, InspectorResult, inspector_id};
use crate::units::u066b::validation::{exact_keys, optional_boolean, optional_string};

fn err(message: impl Into<String>) -> InspectorProtocolError {
    InspectorProtocolError(message.into())
}

// ---------------------------------------------------------------------------
// worker/cdp/protocol.ts
// ---------------------------------------------------------------------------

/// Parsed client request.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpRequest {
    pub id: f64,
    pub method: String,
    pub params: Map<String, Value>,
}

/// Outbound CDP event.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpNotification {
    pub method: String,
    pub params: Map<String, Value>,
}

/// A connected DevTools transport.
pub trait CdpTransport: Send {
    /// Send one outbound payload.
    fn send(&self, payload: Value);
    /// Close the connection.
    fn close(&self);
}

/// Parse one DevTools request before routing it (`parseCdpRequest`).
pub fn parse_cdp_request(value: &Value) -> InspectorResult<CdpRequest> {
    let invalid = || err("inspector CDP: invalid request");
    let Some(record) = value.as_object() else {
        return Err(invalid());
    };
    let id = record.get("id").and_then(Value::as_f64);
    let method = record.get("method").and_then(Value::as_str);
    let valid_id = matches!(id, Some(number) if number.fract() == 0.0
        && number.is_finite()
        && number >= 0.0
        && number <= 9_007_199_254_740_991.0);
    if !valid_id || method.is_none_or(|text| text.is_empty()) {
        return Err(invalid());
    }
    let params = match record.get("params") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(invalid()),
    };
    Ok(CdpRequest {
        id: id.expect("validated"),
        method: method.expect("validated").to_owned(),
        params,
    })
}

/// Build a stable CDP error response (`cdpError`).
pub fn cdp_error(id: f64, code: i64, message: &str) -> Value {
    json!({ "id": id, "error": { "code": code, "message": message } })
}

/// Build a successful CDP response envelope.
pub fn cdp_result(id: f64, result: Value) -> Value {
    json!({ "id": id, "result": result })
}

/// JSON-RPC error code used for every domain operation failure.
pub const CDP_DOMAIN_ERROR_CODE: i64 = -32000;

/// Send one failed CDP operation using the domain error code
/// (`sendCdpFailure`). The TypeScript version stringifies non-`Error` throws;
/// failures inside the native implementation are already message strings.
pub fn send_cdp_failure(transport: &dyn CdpTransport, request: &CdpRequest, message: &str) {
    transport.send(cdp_error(request.id, CDP_DOMAIN_ERROR_CODE, message));
}

/// Settle one finished CDP operation through the transport: success carries
/// `{ id, result }`, failure the domain error envelope. This is the
/// synchronous core of `respondToCdpRequest`; async callers resolve their
/// operation first and settle through the same branch structure.
pub fn settle_cdp_request(
    transport: &dyn CdpTransport,
    request: &CdpRequest,
    outcome: Result<Value, InspectorProtocolError>,
) {
    match outcome {
        Ok(result) => transport.send(cdp_result(request.id, result)),
        Err(error) => send_cdp_failure(transport, request, &error.0),
    }
}

// ---------------------------------------------------------------------------
// worker/cdp/target.ts
// ---------------------------------------------------------------------------

/// Page-target identity used by discovery and scaffold responses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdpTargetDescriptor {
    pub target_id: String,
    pub title: String,
}

/// Result of scaffold routing: either an owned response or the unowned
/// sentinel, mirroring `object | typeof CDP_METHOD_NOT_HANDLED`.
#[derive(Debug, Clone, PartialEq)]
pub enum ScaffoldOutcome {
    /// The scaffold owns this method and produced its response.
    Handled(Value),
    /// The method belongs to a different domain.
    NotHandled,
}

fn scaffold_frame() -> Value {
    json!({
        "id": "dsh-inspector-host-frame",
        "loaderId": "dsh-inspector-loader",
        "url": "dsh://host",
        "domainAndRegistry": "",
        "securityOrigin": "dsh://host",
        "mimeType": "text/html",
        "secureContextType": "Secure",
        "crossOriginIsolatedContextType": "NotIsolated",
        "gatedAPIFeatures": []
    })
}

/// Handle one Worker-local identity or page scaffold method
/// (`handleScaffold`). The TypeScript implementation reads
/// `process.versions.v8` for `Browser.getVersion`; the native host passes its
/// embedded JavaScript engine version (or the empty string when no engine is
/// embedded) explicitly so the response shape stays exact.
pub fn handle_scaffold(
    request: &CdpRequest,
    target: &CdpTargetDescriptor,
    js_version: &str,
) -> ScaffoldOutcome {
    let frame = scaffold_frame();
    match request.method.as_str() {
        "Page.enable"
        | "Page.disable"
        | "Page.setLifecycleEventsEnabled"
        | "Target.setDiscoverTargets"
        | "Target.setAutoAttach"
        | "Log.enable"
        | "Log.disable"
        | "Console.enable"
        | "Console.disable" => ScaffoldOutcome::Handled(json!({})),
        "Page.getFrameTree" => ScaffoldOutcome::Handled(json!({
            "frameTree": { "frame": frame, "childFrames": [] }
        })),
        "Page.getResourceTree" => ScaffoldOutcome::Handled(json!({
            "frameTree": { "frame": frame, "resources": [] }
        })),
        "Page.getNavigationHistory" => ScaffoldOutcome::Handled(json!({
            "currentIndex": 0,
            "entries": [{
                "id": 1,
                "url": frame["url"],
                "userTypedURL": frame["url"],
                "title": target.title,
                "transitionType": "typed"
            }]
        })),
        "Target.getTargetInfo" => ScaffoldOutcome::Handled(json!({
            "targetInfo": {
                "targetId": target.target_id,
                "type": "page",
                "title": target.title,
                "url": frame["url"],
                "attached": true,
                "canAccessOpener": false
            }
        })),
        "Browser.getVersion" => ScaffoldOutcome::Handled(json!({
            "protocolVersion": "1.3",
            "product": "dsh-experimental-inspector/0",
            "revision": "@experimental",
            "userAgent": "dsh-experimental-inspector",
            "jsVersion": js_version
        })),
        _ => ScaffoldOutcome::NotHandled,
    }
}

// ---------------------------------------------------------------------------
// worker/cdp/domains/debugger/cdp-params.ts
// ---------------------------------------------------------------------------

/// Parse Debugger.evaluateOnCallFrame without silently accepting unsupported
/// options (`parseCallFrameEvaluation`).
pub fn parse_call_frame_evaluation(
    params: &Map<String, Value>,
) -> InspectorResult<RuntimeCallFrameEvaluationRequest> {
    exact_keys(
        params,
        &[
            "callFrameId",
            "expression",
            "objectGroup",
            "includeCommandLineAPI",
            "silent",
            "returnByValue",
            "generatePreview",
            "throwOnSideEffect",
            "timeout",
        ],
        "Debugger.evaluateOnCallFrame parameters",
    )?;
    let call_frame_id = params.get("callFrameId").and_then(Value::as_str);
    let expression = params.get("expression").and_then(Value::as_str);
    if call_frame_id.is_none() || expression.is_none() {
        return Err(err(
            "Debugger.evaluateOnCallFrame requires callFrameId and expression",
        ));
    }
    let timeout = match params.get("timeout") {
        None => None,
        Some(value) => match value.as_f64() {
            Some(number) if number.is_finite() && number >= 0.0 => Some(number),
            _ => {
                return Err(err(
                    "Debugger.evaluateOnCallFrame timeout must be a non-negative number",
                ));
            }
        },
    };
    Ok(RuntimeCallFrameEvaluationRequest {
        call_frame_id: call_frame_id.expect("validated").to_owned(),
        expression: expression.expect("validated").to_owned(),
        object_group: optional_string(params, "objectGroup")?,
        include_command_line_api: optional_boolean(params, "includeCommandLineAPI")?,
        silent: optional_boolean(params, "silent")?,
        return_by_value: optional_boolean(params, "returnByValue")?,
        generate_preview: optional_boolean(params, "generatePreview")?,
        throw_on_side_effect: optional_boolean(params, "throwOnSideEffect")?,
        timeout_ms: timeout,
    })
}

/// Find a ScriptId carried directly or by a Debugger location parameter
/// (`requestScriptId`).
pub fn request_script_id(params: &Map<String, Value>) -> Option<String> {
    if let Some(script_id) = params.get("scriptId").and_then(Value::as_str) {
        return Some(script_id.to_owned());
    }
    for key in ["location", "start", "end"] {
        let Some(Value::Object(location)) = params.get(key) else {
            continue;
        };
        if let Some(script_id) = location.get("scriptId").and_then(Value::as_str) {
            return Some(script_id.to_owned());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// worker/cdp/domains/native.ts — Host-native domain ownership and forwarding
// ---------------------------------------------------------------------------

/// Explicit Host-native CDP domains forwarded through the native adapter.
pub const NATIVE_DOMAINS: &[&str] = &["Runtime", "Profiler", "HeapProfiler", "Schema"];

/// Test whether the native adapter owns a CDP method (`owns` in
/// `HostNativeDomainSession`): the method prefix before the first `.` must be
/// a native domain.
pub fn owns_native_method(method: &str) -> bool {
    let prefix = match method.find('.') {
        Some(index) => &method[..index],
        // `method.slice(0, method.indexOf('.'))` with indexOf === -1 yields
        // the empty string in JavaScript, which never matches a domain.
        None => "",
    };
    NATIVE_DOMAINS.contains(&prefix)
}

/// Whether one native notification passes the adapter's forwarding filter
/// (the `subscribe` callback in `HostNativeDomainSession`):
/// non-owned methods and the shared Console events are dropped, and
/// `Runtime.executionContextCreated` is forwarded only for default contexts.
pub fn should_forward_native_notification(method: &str, params: Option<&Value>) -> bool {
    if !owns_native_method(method)
        || method == "Runtime.consoleAPICalled"
        || method == "Runtime.exceptionThrown"
    {
        return false;
    }
    if method == "Runtime.executionContextCreated" {
        let context = params.and_then(|value| value.get("context"));
        let aux_data = context.and_then(|value| {
            if value.is_object() {
                value.get("auxData")
            } else {
                None
            }
        });
        let is_default = aux_data.and_then(|value| {
            if value.is_object() {
                value.get("isDefault")
            } else {
                None
            }
        });
        if is_default != Some(&Value::Bool(true)) {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// worker/inspection/realm.ts — realm lifecycle model
// ---------------------------------------------------------------------------

/// Capabilities bound to one realm backend.
#[derive(Debug, Clone, PartialEq)]
pub enum RealmCapability<T> {
    /// The backend is available for this realm session.
    Supported(T),
    /// The backend is unavailable; the reason is user-visible.
    Unsupported { reason: String },
}

/// Stable description of one active realm generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorRealmDescriptor {
    pub realm_id: String,
    pub source_id: String,
    pub generation: String,
    pub kind: CordisRealmKind,
    pub label: String,
}

/// Host or Client realm kind in a descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CordisRealmKind {
    Host,
    Client,
}

impl CordisRealmKind {
    /// Wire kind name.
    pub fn as_str(&self) -> &'static str {
        match self {
            CordisRealmKind::Host => "host",
            CordisRealmKind::Client => "client",
        }
    }
}

/// Execution-context ownership for one realm.
#[derive(Debug, Clone, PartialEq)]
pub enum InspectorRealmContext {
    Native,
    Synthetic {
        id: f64,
        unique_id: String,
        origin: String,
    },
}

/// Host realm Runtime operations (`HOST_RUNTIME_OPERATIONS`).
pub const HOST_RUNTIME_OPERATIONS: &[RuntimeOperation] = &[
    RuntimeOperation::Evaluate,
    RuntimeOperation::GetProperties,
    RuntimeOperation::CallFunction,
    RuntimeOperation::AwaitPromise,
    RuntimeOperation::ReleaseObject,
    RuntimeOperation::ReleaseObjectGroup,
    RuntimeOperation::GlobalLexicalScopeNames,
];

/// Complete Host realm capability declaration (the `capabilities` field of
/// `HostInspectorRealm`).
pub fn host_realm_capabilities() -> InspectorRealmCapabilities {
    InspectorRealmCapabilities {
        runtime: HOST_RUNTIME_OPERATIONS.to_vec(),
        console: vec![
            ConsoleOperation::Events,
            ConsoleOperation::Exceptions,
            ConsoleOperation::Clear,
        ],
        sources: vec![
            SourceOperation::Catalog,
            SourceOperation::Content,
            SourceOperation::SourceMap,
        ],
        debugger: vec![
            DebuggerOperation::Breakpoint,
            DebuggerOperation::Pause,
            DebuggerOperation::Resume,
            DebuggerOperation::Step,
            DebuggerOperation::CallFrame,
        ],
    }
}

/// Unsupported Client debugger capability (`clientDebuggerCapability`).
pub fn client_debugger_capability<T>() -> RealmCapability<T> {
    RealmCapability::Unsupported {
        reason: "Client native debugging is unavailable".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// worker/inspection/cordis-query.ts
// ---------------------------------------------------------------------------

/// Execute one closed Inspector query against the shared semantic reader
/// (`executeInspectorQuery`). The oracle's only query operation returns the
/// tree itself; the result envelope echoes the query's `op` discriminator.
pub fn execute_inspector_query(
    reader: &dyn CordisRuntimeTreeReader,
    op: &str,
) -> InspectorResult<Value> {
    let tree = reader.get_tree()?;
    Ok(json!({
        "op": op,
        "tree": serde_json::to_value(&tree).unwrap_or(Value::Null)
    }))
}

// ---------------------------------------------------------------------------
// worker/realms/client/scripts.ts — realm-stable script identity
// ---------------------------------------------------------------------------

/// Allocates one shared script identity namespace for all backends in a
/// Client realm (`ClientScriptIdentity`).
pub struct ClientScriptIdentity {
    public_by_local: Mutex<HashMap<String, String>>,
    context_id: f64,
}

impl ClientScriptIdentity {
    /// Create the allocator for one Client execution context.
    pub fn new(context_id: f64) -> Self {
        Self {
            public_by_local: Mutex::new(HashMap::new()),
            context_id,
        }
    }

    /// Convert a Client-local key to the realm's public Runtime script key.
    /// The first conversion in a context allocates
    /// `client:<abs(contextId)>:1` and subsequent distinct keys increment.
    pub fn to_runtime(&self, local_key: &str) -> InspectorResult<String> {
        let mut map = self
            .public_by_local
            .lock()
            .expect("script identity poisoned");
        if let Some(existing) = map.get(local_key) {
            return Ok(existing.clone());
        }
        let script_key = inspector_id(
            &format!(
                "client:{}:{}",
                self.context_id.abs().round() as u64,
                map.len() + 1
            ),
            "scriptKey",
        )?;
        map.insert(local_key.to_owned(), script_key.clone());
        Ok(script_key)
    }
}

// ---------------------------------------------------------------------------
// worker/realms/host/scripts.ts + values.ts
// ---------------------------------------------------------------------------

/// Convert a native inspector script id into the realm backend identity
/// namespace (`hostScriptKey`).
pub fn host_script_key(value: &str) -> InspectorResult<String> {
    inspector_id(value, "scriptKey")
}

/// Test whether a native protocol value is a non-array object record
/// (`isNativeRecord`).
pub fn is_native_record(value: &Value) -> bool {
    value.is_object()
}

/// Require a native protocol object record (`requireNativeRecord`).
pub fn require_native_record<'a>(
    value: &'a Value,
    label: &str,
) -> InspectorResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| err(format!("{label} must be an object")))
}

/// Include an optional field only when the native request supplied a value
/// (`optionalNativeField`).
pub fn optional_native_field(key: &str, value: Option<Value>) -> Map<String, Value> {
    let mut record = Map::new();
    if let Some(value) = value {
        record.insert(key.to_owned(), value);
    }
    record
}

/// Integer test used by the Host source catalog (`isInteger` in
/// `worker/realms/host/sources.ts`): a non-negative safe integer.
pub fn is_non_negative_integer(value: &Value) -> bool {
    matches!(value.as_f64(), Some(number) if number.fract() == 0.0
        && number >= 0.0
        && number <= 9_007_199_254_740_991.0)
}

// ---------------------------------------------------------------------------
// worker/realms/host/sources.ts — scriptParsed notification extraction
// ---------------------------------------------------------------------------

use crate::units::u066b::cdp::RuntimeScript;

/// Decode one `Debugger.scriptParsed` parameter object into the realm-neutral
/// script descriptor plus its native script id (the validation half of
/// `HostSourceBackend.receive`). Returns `None` for malformed notifications,
/// which the oracle silently drops.
pub fn parse_host_script_parsed(params: &Value) -> Option<(RuntimeScript, String)> {
    let script_id = params.get("scriptId").and_then(Value::as_str)?.to_owned();
    let url = params.get("url").and_then(Value::as_str)?.to_owned();
    if !is_non_negative_integer(params.get("startLine").unwrap_or(&Value::Null))
        || !is_non_negative_integer(params.get("startColumn").unwrap_or(&Value::Null))
        || !is_non_negative_integer(params.get("endLine").unwrap_or(&Value::Null))
        || !is_non_negative_integer(params.get("endColumn").unwrap_or(&Value::Null))
    {
        return None;
    }
    let number = |key: &str| params.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let script_key = host_script_key(&script_id).ok()?;
    let descriptor = RuntimeScript {
        script_key,
        url,
        hash: params
            .get("hash")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        build_id: params
            .get("buildId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        source_map_url: match params.get("sourceMapURL").and_then(Value::as_str) {
            Some(value) if !value.is_empty() => Some(value.to_owned()),
            _ => None,
        },
        start_line: number("startLine"),
        start_column: number("startColumn"),
        end_line: number("endLine"),
        end_column: number("endColumn"),
        execution_context_id: match params.get("executionContextId") {
            Some(value) if is_non_negative_integer(value) => value.as_f64(),
            _ => None,
        },
        is_module: params.get("isModule").and_then(Value::as_bool),
        length: match params.get("length") {
            Some(value) if is_non_negative_integer(value) => value.as_f64(),
            _ => None,
        },
    };
    Some((descriptor, script_id))
}

// ---------------------------------------------------------------------------
// worker/bridge/session.ts — Client session cleanup delivery
// ---------------------------------------------------------------------------

/// Minimal source-registry seam used by session cleanup: the registry either
/// accepts the frame or fails because the generation is gone.
pub trait InspectorSourceCleanupSink {
    /// Send one frame to a live source generation.
    ///
    /// # Errors
    /// Fails when the source transport is already closed.
    fn send(&self, frame: Value) -> Result<(), InspectorProtocolError>;
}

/// Send cleanup to an active Client generation when its transport is still
/// usable (`sendClientSessionClosed`). Source removal already invalidates
/// every session owned by the generation, so a closed transport is ignored.
pub fn send_client_session_closed(sink: &dyn InspectorSourceCleanupSink, frame: Value) {
    // Source removal already invalidates every session owned by this generation.
    let _source_closed = sink.send(frame);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    struct RecordingTransport {
        sent: Mutex<Vec<Value>>,
    }

    impl CdpTransport for RecordingTransport {
        fn send(&self, payload: Value) {
            self.sent.lock().unwrap().push(payload);
        }
        fn close(&self) {}
    }

    #[test]
    fn parse_request_validation() {
        let request = parse_cdp_request(&json!({ "id": 1, "method": "Page.enable" })).unwrap();
        assert_eq!(request.id, 1.0);
        assert_eq!(request.method, "Page.enable");
        assert!(request.params.is_empty());

        assert!(parse_cdp_request(&json!({ "id": -1, "method": "x" })).is_err());
        assert!(parse_cdp_request(&json!({ "id": 1.5, "method": "x" })).is_err());
        assert!(parse_cdp_request(&json!({ "id": 1, "method": "" })).is_err());
        assert!(parse_cdp_request(&json!({ "id": 1, "method": "x", "params": [] })).is_err());
        let error = parse_cdp_request(&json!(null)).unwrap_err();
        assert_eq!(error.0, "inspector CDP: invalid request");
    }

    #[test]
    fn failure_envelope_shape() {
        let transport = RecordingTransport {
            sent: Mutex::new(Vec::new()),
        };
        let request = parse_cdp_request(&json!({ "id": 7, "method": "x" })).unwrap();
        send_cdp_failure(&transport, &request, "boom");
        let sent = transport.sent.lock().unwrap();
        assert_eq!(
            sent[0],
            json!({ "id": 7, "error": { "code": -32000, "message": "boom" } })
        );
    }

    #[test]
    fn scaffold_owned_methods() {
        let target = CdpTargetDescriptor {
            target_id: "t".into(),
            title: "Host".into(),
        };
        let request =
            parse_cdp_request(&json!({ "id": 1, "method": "Browser.getVersion" })).unwrap();
        let ScaffoldOutcome::Handled(result) = handle_scaffold(&request, &target, "12.0.0") else {
            panic!("owned");
        };
        assert_eq!(result["protocolVersion"], json!("1.3"));
        assert_eq!(result["product"], json!("dsh-experimental-inspector/0"));
        assert_eq!(result["jsVersion"], json!("12.0.0"));

        let request =
            parse_cdp_request(&json!({ "id": 1, "method": "Page.getNavigationHistory" })).unwrap();
        let ScaffoldOutcome::Handled(result) = handle_scaffold(&request, &target, "") else {
            panic!("owned");
        };
        assert_eq!(result["currentIndex"], json!(0));
        assert_eq!(result["entries"][0]["url"], json!("dsh://host"));
        assert_eq!(result["entries"][0]["title"], json!("Host"));

        let request = parse_cdp_request(&json!({ "id": 1, "method": "Debugger.enable" })).unwrap();
        assert_eq!(
            handle_scaffold(&request, &target, ""),
            ScaffoldOutcome::NotHandled
        );

        let request = parse_cdp_request(&json!({ "id": 1, "method": "Page.enable" })).unwrap();
        assert_eq!(
            handle_scaffold(&request, &target, ""),
            ScaffoldOutcome::Handled(json!({}))
        );
    }

    #[test]
    fn call_frame_evaluation_parsing() {
        let params = json!({
            "callFrameId": "f",
            "expression": "1+1",
            "timeout": 25,
            "silent": true
        })
        .as_object()
        .unwrap()
        .clone();
        let parsed = parse_call_frame_evaluation(&params).unwrap();
        assert_eq!(parsed.call_frame_id, "f");
        assert_eq!(parsed.timeout_ms, Some(25.0));
        assert_eq!(parsed.silent, Some(true));
        assert_eq!(parsed.object_group, None);

        let missing = json!({ "expression": "x" }).as_object().unwrap().clone();
        let error = parse_call_frame_evaluation(&missing).unwrap_err();
        assert_eq!(
            error.0,
            "Debugger.evaluateOnCallFrame requires callFrameId and expression"
        );

        let unknown = json!({ "callFrameId": "f", "expression": "x", "extra": 1 })
            .as_object()
            .unwrap()
            .clone();
        assert!(parse_call_frame_evaluation(&unknown).is_err());

        let bad_timeout = json!({ "callFrameId": "f", "expression": "x", "timeout": -1 })
            .as_object()
            .unwrap()
            .clone();
        let error = parse_call_frame_evaluation(&bad_timeout).unwrap_err();
        assert_eq!(
            error.0,
            "Debugger.evaluateOnCallFrame timeout must be a non-negative number"
        );
    }

    #[test]
    fn script_id_lookup() {
        let params = json!({ "scriptId": "9" }).as_object().unwrap().clone();
        assert_eq!(request_script_id(&params), Some("9".into()));
        let params = json!({ "location": { "scriptId": "4", "lineNumber": 0 } })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(request_script_id(&params), Some("4".into()));
        let params = json!({ "location": { "lineNumber": 0 }, "start": { "scriptId": "6" } })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(request_script_id(&params), Some("6".into()));
        let params = json!({ "location": [] }).as_object().unwrap().clone();
        assert_eq!(request_script_id(&params), None);
    }

    #[test]
    fn native_domain_ownership() {
        assert!(owns_native_method("Runtime.evaluate"));
        assert!(owns_native_method("Profiler.start"));
        assert!(!owns_native_method("Debugger.enable"));
        assert!(!owns_native_method("Network.enable"));
        // JavaScript `slice(0, -1)` semantics: dotless methods own nothing.
        assert!(!owns_native_method("Runtime"));
    }

    #[test]
    fn native_notification_filter() {
        assert!(!should_forward_native_notification(
            "Runtime.consoleAPICalled",
            None
        ));
        assert!(!should_forward_native_notification(
            "Runtime.exceptionThrown",
            None
        ));
        assert!(!should_forward_native_notification("Debugger.paused", None));
        assert!(should_forward_native_notification(
            "HeapProfiler.addInspectedHeapObject",
            None
        ));
        let non_default = json!({ "context": { "auxData": { "isDefault": false } } });
        assert!(!should_forward_native_notification(
            "Runtime.executionContextCreated",
            Some(&non_default)
        ));
        let default = json!({ "context": { "auxData": { "isDefault": true } } });
        assert!(should_forward_native_notification(
            "Runtime.executionContextCreated",
            Some(&default)
        ));
    }

    #[test]
    fn client_script_identity_allocates_stable_keys() {
        let identity = ClientScriptIdentity::new(3.0);
        let first = identity.to_runtime("local-a").unwrap();
        assert_eq!(first, "client:3:1");
        assert_eq!(identity.to_runtime("local-a").unwrap(), first);
        assert_eq!(identity.to_runtime("local-b").unwrap(), "client:3:2");
    }

    #[test]
    fn client_debugger_is_unsupported() {
        let capability: RealmCapability<()> = client_debugger_capability();
        assert_eq!(
            capability,
            RealmCapability::Unsupported {
                reason: "Client native debugging is unavailable".into()
            }
        );
    }

    #[test]
    fn native_record_validation() {
        assert!(is_native_record(&json!({})));
        assert!(!is_native_record(&json!([])));
        assert!(require_native_record(&json!({ "a": 1 }), "x").is_ok());
        let error = require_native_record(&json!(3), "params").unwrap_err();
        assert_eq!(error.0, "params must be an object");
        assert!(optional_native_field("k", None).is_empty());
        assert_eq!(
            optional_native_field("k", Some(json!(1))).get("k"),
            Some(&json!(1))
        );
    }

    struct FailingSink;
    impl InspectorSourceCleanupSink for FailingSink {
        fn send(&self, _frame: Value) -> Result<(), InspectorProtocolError> {
            Err(err("closed"))
        }
    }

    #[test]
    fn session_closed_swallows_closed_source() {
        send_client_session_closed(&FailingSink, json!({ "type": "closed" }));
    }

    #[test]
    fn host_script_parsed_extraction() {
        let params = json!({
            "scriptId": "42",
            "url": "file:///app.js",
            "hash": "abc",
            "startLine": 0,
            "startColumn": 0,
            "endLine": 10,
            "endColumn": 5,
            "sourceMapURL": "file:///app.js.map",
            "executionContextId": 1,
            "isModule": true,
            "length": 400
        });
        let (script, native_id) = parse_host_script_parsed(&params).expect("valid");
        assert_eq!(native_id, "42");
        assert_eq!(script.script_key, "42");
        assert_eq!(script.source_map_url.as_deref(), Some("file:///app.js.map"));
        assert_eq!(script.execution_context_id, Some(1.0));
        assert_eq!(script.length, Some(400.0));

        // Empty source-map URLs are dropped; a missing hash defaults to "".
        let minimal = json!({
            "scriptId": "7",
            "url": "",
            "startLine": 0,
            "startColumn": 0,
            "endLine": 0,
            "endColumn": 0,
            "sourceMapURL": ""
        });
        let (script, _) = parse_host_script_parsed(&minimal).expect("valid");
        assert_eq!(script.hash, "");
        assert_eq!(script.source_map_url, None);
        assert_eq!(script.execution_context_id, None);

        // Non-integer positions drop the notification entirely.
        let bad = json!({
            "scriptId": "7", "url": "x", "startLine": 0.5,
            "startColumn": 0, "endLine": 0, "endColumn": 0
        });
        assert!(parse_host_script_parsed(&bad).is_none());
    }

    #[test]
    fn host_capabilities_match_oracle() {
        let capabilities = host_realm_capabilities();
        assert_eq!(capabilities.runtime.len(), 7);
        assert_eq!(capabilities.console.len(), 3);
        assert_eq!(capabilities.sources.len(), 3);
        assert_eq!(capabilities.debugger.len(), 5);
    }
}
