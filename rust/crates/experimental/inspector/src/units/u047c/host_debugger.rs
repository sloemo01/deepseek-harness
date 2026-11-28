//! DebuggerBackend implementation over one native Host inspector session.

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value};
use std::sync::Arc;

use crate::units::u046a::cdp::{RuntimeCompletion, RuntimeRemoteObject, RuntimeStackTrace};
use crate::units::u046a::ids::{RuntimeBackendObjectHandle, RuntimeScriptKey};
use crate::units::u047b::debugger_types::{
    RuntimeCallFrameEvaluationRequest, RuntimeDebuggerCallFrame, RuntimeDebuggerEnableRequest,
    RuntimeDebuggerEvent, RuntimeDebuggerLocation, RuntimeDebuggerResumeRequest,
    RuntimeDebuggerScope,
};
use crate::units::u047b::realm::{BackendDisposer, DebuggerBackend, RealmBackendResult};

use super::host_bridge::{HostInspectorSession, HostNotificationChannel};

/// Projection operations owned by the Host Runtime adapter. This seam is deliberately
/// narrow because the Runtime adapter itself belongs to the parallel Host-runtime unit.
#[async_trait]
pub trait HostRuntimeProjection: Send + Sync {
    async fn completion(
        &self,
        value: &Map<String, Value>,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>>;
    async fn remote_object(
        &self,
        value: Option<&Value>,
    ) -> RealmBackendResult<RuntimeRemoteObject<RuntimeBackendObjectHandle>>;
    fn stack_trace(&self, value: &Value) -> RuntimeStackTrace;
}

/// Native Host debugger adapted to common commands, Runtime values, and events.
pub struct HostDebuggerBackend {
    target: Arc<HostInspectorSession>,
    runtime: Arc<dyn HostRuntimeProjection>,
    events: Arc<HostNotificationChannel<RuntimeDebuggerEvent<RuntimeBackendObjectHandle>>>,
}

impl HostDebuggerBackend {
    pub fn new(
        target: Arc<HostInspectorSession>,
        runtime: Arc<dyn HostRuntimeProjection>,
    ) -> Arc<Self> {
        let runtime_for_projection = runtime.clone();
        let events = HostNotificationChannel::new(
            target.clone(),
            |message| {
                message.method == "Debugger.resumed"
                    || message.method == "Debugger.breakpointResolved"
                    || message.method == "Debugger.paused"
            },
            Arc::new(move |message| {
                let runtime = runtime_for_projection.clone();
                Box::pin(async move {
                    if message.method == "Debugger.resumed" {
                        Some(RuntimeDebuggerEvent::Resumed)
                    } else if message.method == "Debugger.breakpointResolved" {
                        breakpoint_resolved(message.params.as_ref())
                    } else {
                        paused_event(runtime.as_ref(), message.params.as_ref()).await
                    }
                })
            }),
        );
        Arc::new(Self {
            target,
            runtime,
            events,
        })
    }

    /// Release the native notification subscription.
    pub fn close(&self) {
        self.events.close();
    }
}

#[async_trait]
impl DebuggerBackend for HostDebuggerBackend {
    async fn enable(
        &self,
        request: &RuntimeDebuggerEnableRequest,
    ) -> RealmBackendResult<Map<String, Value>> {
        let mut params = Map::new();
        optional_native_field(
            &mut params,
            "maxScriptsCacheSize",
            request.max_scripts_cache_size,
        );
        self.target.request("Debugger.enable", params).await
    }

    async fn disable(&self) -> RealmBackendResult<Map<String, Value>> {
        self.target.request("Debugger.disable", Map::new()).await
    }

    async fn pause(&self) -> RealmBackendResult<Map<String, Value>> {
        self.target.request("Debugger.pause", Map::new()).await
    }

    async fn resume(
        &self,
        request: &RuntimeDebuggerResumeRequest,
    ) -> RealmBackendResult<Map<String, Value>> {
        let mut params = Map::new();
        optional_native_field(
            &mut params,
            "terminateOnResume",
            request.terminate_on_resume,
        );
        self.target.request("Debugger.resume", params).await
    }

    async fn evaluate_on_call_frame(
        &self,
        request: &RuntimeCallFrameEvaluationRequest,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>> {
        let mut params = Map::new();
        params.insert(
            "callFrameId".to_owned(),
            Value::String(request.call_frame_id.clone()),
        );
        params.insert(
            "expression".to_owned(),
            Value::String(request.expression.clone()),
        );
        optional_native_field(&mut params, "objectGroup", request.object_group.clone());
        optional_native_field(
            &mut params,
            "includeCommandLineAPI",
            request.include_command_line_api,
        );
        optional_native_field(&mut params, "silent", request.silent);
        optional_native_field(&mut params, "returnByValue", request.return_by_value);
        optional_native_field(&mut params, "generatePreview", request.generate_preview);
        optional_native_field(
            &mut params,
            "throwOnSideEffect",
            request.throw_on_side_effect,
        );
        optional_native_field(&mut params, "timeout", request.timeout_ms);
        let response = self
            .target
            .request("Debugger.evaluateOnCallFrame", params)
            .await?;
        self.runtime.completion(&response).await
    }

    fn subscribe(
        &self,
        listener: Box<dyn Fn(RuntimeDebuggerEvent<RuntimeBackendObjectHandle>) + Send + Sync>,
    ) -> BackendDisposer {
        self.events.subscribe(Arc::new(move |event| {
            listener((*event).clone());
        }))
    }
}

/// Parse one optional native `Debugger.paused` notification.
pub async fn paused_event(
    runtime: &dyn HostRuntimeProjection,
    params: Option<&Map<String, Value>>,
) -> Option<RuntimeDebuggerEvent<RuntimeBackendObjectHandle>> {
    let params = params?;
    let call_frames = params.get("callFrames")?.as_array()?;
    let reason = params.get("reason")?.as_str()?;
    let parsed_frames = dsh_prelude::futures::future::join_all(
        call_frames
            .iter()
            .map(|frame| parse_call_frame(runtime, frame)),
    )
    .await;
    let mut frames = Vec::with_capacity(call_frames.len());
    for frame in parsed_frames {
        frames.push(frame.ok()?);
    }
    let hit_breakpoints = params.get("hitBreakpoints").and_then(|value| {
        is_string_array(value).then(|| {
            value
                .as_array()
                .expect("checked array")
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
    });
    Some(RuntimeDebuggerEvent::Paused {
        call_frames: frames,
        reason: reason.to_owned(),
        data: params.get("data").cloned(),
        hit_breakpoints,
        async_stack_trace: params
            .get("asyncStackTrace")
            .map(|stack| runtime.stack_trace(stack)),
    })
}

async fn parse_call_frame(
    runtime: &dyn HostRuntimeProjection,
    value: &Value,
) -> RealmBackendResult<RuntimeDebuggerCallFrame<RuntimeBackendObjectHandle>> {
    let record = require_native_record(value, "Host Debugger call frame")?;
    if record.get("callFrameId").and_then(Value::as_str).is_none()
        || record.get("functionName").and_then(Value::as_str).is_none()
        || record.get("url").and_then(Value::as_str).is_none()
        || !record.get("scopeChain").is_some_and(Value::is_array)
    {
        return Err("Host Debugger returned an invalid call frame".to_owned());
    }
    let scope_values = record
        .get("scopeChain")
        .and_then(Value::as_array)
        .expect("checked array");
    let mut scopes = Vec::with_capacity(scope_values.len());
    for scope in dsh_prelude::futures::future::join_all(
        scope_values.iter().map(|scope| parse_scope(runtime, scope)),
    )
    .await
    {
        scopes.push(scope?);
    }
    Ok(RuntimeDebuggerCallFrame {
        call_frame_id: record
            .get("callFrameId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        function_name: record
            .get("functionName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        function_location: record
            .get("functionLocation")
            .map(parse_location)
            .transpose()?,
        location: parse_location(record.get("location").unwrap_or(&Value::Null))?,
        url: record
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        scope_chain: scopes,
        this_object: runtime.remote_object(record.get("this")).await?,
        return_value: if record.contains_key("returnValue") {
            Some(runtime.remote_object(record.get("returnValue")).await?)
        } else {
            None
        },
    })
}

async fn parse_scope(
    runtime: &dyn HostRuntimeProjection,
    value: &Value,
) -> RealmBackendResult<RuntimeDebuggerScope<RuntimeBackendObjectHandle>> {
    let record = require_native_record(value, "Host Debugger scope")?;
    let Some(kind) = record.get("type").and_then(Value::as_str) else {
        return Err("Host Debugger returned an invalid scope".to_owned());
    };
    Ok(RuntimeDebuggerScope {
        kind: kind.to_owned(),
        object: runtime.remote_object(record.get("object")).await?,
        name: record
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned),
        start_location: record
            .get("startLocation")
            .map(parse_location)
            .transpose()?,
        end_location: record.get("endLocation").map(parse_location).transpose()?,
    })
}

/// Parse one `Debugger.breakpointResolved` notification payload.
pub fn breakpoint_resolved(
    params: Option<&Map<String, Value>>,
) -> Option<RuntimeDebuggerEvent<RuntimeBackendObjectHandle>> {
    let params = params?;
    let breakpoint_id = params.get("breakpointId")?.as_str()?;
    let location_value = params.get("location")?;
    Some(RuntimeDebuggerEvent::BreakpointResolved {
        breakpoint_id: breakpoint_id.to_owned(),
        location: parse_location(location_value).ok()?,
    })
}

/// Convert a Node inspector script location to the realm backend identity namespace.
pub fn parse_location(value: &Value) -> RealmBackendResult<RuntimeDebuggerLocation> {
    let record = require_native_record(value, "Host Debugger location")?;
    let script_id = record.get("scriptId").and_then(Value::as_str);
    let line_number = record.get("lineNumber").and_then(ecmascript_safe_integer);
    if script_id.is_none() || line_number.is_none() {
        return Err("Host Debugger returned an invalid location".to_owned());
    }
    let column_number = match record.get("columnNumber") {
        None => None,
        Some(value) => {
            let Some(column) = ecmascript_safe_integer(value) else {
                return Err("Host Debugger returned an invalid location column".to_owned());
            };
            Some(column)
        }
    };
    Ok(RuntimeDebuggerLocation {
        script_key: host_script_key(script_id.unwrap_or_default())?,
        line_number: line_number.unwrap_or_default(),
        column_number,
    })
}

fn ecmascript_safe_integer(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .filter(|number| (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(number))
}

/// Convert a Node inspector script id into the realm backend identity namespace.
pub fn host_script_key(value: &str) -> RealmBackendResult<RuntimeScriptKey> {
    RuntimeScriptKey::new(value)
}

pub fn is_string_array(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
}

pub fn require_native_record<'a>(
    value: &'a Value,
    label: &str,
) -> RealmBackendResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))
}

pub fn optional_native_field<T: Into<Value>>(
    object: &mut Map<String, Value>,
    key: &str,
    value: Option<T>,
) {
    if let Some(value) = value {
        object.insert(key.to_owned(), value.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_locations_and_string_arrays_exactly() {
        let location =
            parse_location(&json!({"scriptId": "12", "lineNumber": 4, "columnNumber": 8}))
                .expect("location");
        assert_eq!(location.script_key.as_str(), "12");
        assert_eq!(location.line_number, 4);
        assert_eq!(location.column_number, Some(8));
        let negative =
            parse_location(&json!({"scriptId": "12", "lineNumber": -1, "columnNumber": -2}))
                .expect("ECMAScript safe negative location");
        assert_eq!(negative.line_number, -1);
        assert_eq!(negative.column_number, Some(-2));
        assert!(is_string_array(&json!(["a", "b"])));
        assert!(!is_string_array(&json!(["a", 1])));
        assert_eq!(
            parse_location(&json!({"scriptId": "12", "lineNumber": 4, "columnNumber": 1.5}))
                .expect_err("fractional column"),
            "Host Debugger returned an invalid location column"
        );
    }

    #[test]
    fn parses_breakpoint_resolution() {
        let params = json!({"breakpointId": "bp", "location": {"scriptId": "1", "lineNumber": 2}})
            .as_object()
            .expect("object")
            .clone();
        assert!(matches!(
            breakpoint_resolved(Some(&params)),
            Some(RuntimeDebuggerEvent::BreakpointResolved { .. })
        ));
    }
}
