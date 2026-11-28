//! RuntimeBackend implementation over one native inspector session.
//!
//! Port of `worker/realms/host/runtime.ts`: Host Runtime adapter preserving native
//! engine semantics behind realm-neutral values.
//!
//! Cross-lane facades:
//! - [`HostInspectorSession`] is the narrow seam owned cross-lane by u047c
//!   (`worker/realms/host/bridge.ts`): one native engine protocol transport with
//!   request/response and notification subscription. This unit depends only on the
//!   narrow trait; the integrator must bind a real transport implementation.
//! - `hostScriptKey` (u066b, `worker/realms/host/scripts.ts`) is an identity-passing
//!   branded conversion inlined here as [`host_script_key`].
//! - `isNativeRecord`/`requireNativeRecord`/`optionalNativeField` (u066b,
//!   `worker/realms/host/values.ts`) are trivial native-record readers inlined here.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{
    RuntimeAwaitPromiseRequest, RuntimeBackendObjectReference, RuntimeCallArgument,
    RuntimeCallFrame, RuntimeCallFunctionRequest, RuntimeCompletion, RuntimeEvaluateRequest,
    RuntimeExceptionDetails, RuntimeExecutionContext, RuntimeGetPropertiesRequest,
    RuntimeInternalPropertyDescriptor, RuntimePrivatePropertyDescriptor, RuntimeProperties,
    RuntimePropertyDescriptor, RuntimeRemoteObject, RuntimeRemoteObjectDescriptor,
    RuntimeStackTrace,
};
use crate::units::u046a::cordis::{InspectorObjectReference, parse_inspector_object_reference};
use crate::units::u046a::ids::{RuntimeBackendObjectHandle, RuntimeScriptKey};

/// Self-contained function sent through the native protocol to identify its `this`
/// object in the inspected realm. Byte-identical to the TypeScript template.
pub const IDENTIFY_REALM_OBJECT_FUNCTION: &str = "function () {\n  const table = globalThis[Symbol.for(\"dsh.inspector.realm-object-registries\")]\n  if (!(table instanceof Map)) return undefined\n  for (const registry of table.values()) {\n    const reference = registry.identify(this)\n    if (reference !== undefined) return reference\n  }\n  return undefined\n}";

/// Raw notification emitted by a native engine protocol backend.
#[derive(Clone, Debug, PartialEq)]
pub struct HostInspectorNotification {
    pub method: String,
    pub params: Option<Map<String, Value>>,
}

/// Narrow native-inspector transport seam consumed by the Host Runtime backend.
///
/// Cross-lane facade for `worker/realms/host/bridge.ts` (u047c): implementors drive
/// one native engine session (request/response plus domain notifications).
#[async_trait]
pub trait HostInspectorSession: Send + Sync {
    /// Issue one native protocol request and return its result record.
    async fn request(
        &self,
        method: &str,
        params: Map<String, Value>,
    ) -> Result<Map<String, Value>, String>;

    /// Subscribe to native protocol notifications; the returned disposer detaches.
    fn subscribe(
        &self,
        listener: Box<dyn Fn(&HostInspectorNotification) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;
}

/// Test whether a native protocol value is a non-array object record.
pub fn is_native_record(value: &Value) -> bool {
    value.is_object()
}

/// Require a native protocol object record.
pub fn require_native_record<'a>(
    value: &'a Value,
    label: &str,
) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))
}

fn optional_native_field(params: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        params.insert(key.to_owned(), value);
    }
}

fn optional_native_bool(params: &mut Map<String, Value>, key: &str, value: Option<bool>) {
    optional_native_field(params, key, value.map(Value::Bool));
}

fn optional_native_string(params: &mut Map<String, Value>, key: &str, value: Option<String>) {
    optional_native_field(params, key, value.map(Value::String));
}

/// Convert a Node inspector script id into the realm backend identity namespace.
pub fn host_script_key(value: &str) -> Result<RuntimeScriptKey, String> {
    RuntimeScriptKey::new(value)
}

fn backend_handle(value: &str) -> Result<RuntimeBackendObjectHandle, String> {
    RuntimeBackendObjectHandle::new(value)
}

fn default_context(context_id: Option<u64>) -> Option<RuntimeExecutionContext> {
    context_id.map(|id| RuntimeExecutionContext::Numeric { id })
}

/// Insert the native context selector for one engine request.
fn native_context(
    params: &mut Map<String, Value>,
    context: Option<&RuntimeExecutionContext>,
    numeric_key: &str,
) {
    if let Some(context) = context {
        match context {
            RuntimeExecutionContext::Numeric { id } => {
                params.insert(numeric_key.to_owned(), Value::from(*id));
            }
            RuntimeExecutionContext::Unique { id } => {
                params.insert("uniqueContextId".to_owned(), Value::String(id.clone()));
            }
        }
    }
}

fn to_native_argument(
    value: &RuntimeCallArgument<RuntimeBackendObjectHandle>,
) -> Map<String, Value> {
    let mut object = Map::new();
    match value {
        RuntimeCallArgument::Value { value } => {
            object.insert("value".to_owned(), value.clone());
        }
        RuntimeCallArgument::Unserializable { value } => {
            object.insert(
                "unserializableValue".to_owned(),
                Value::String(value.clone()),
            );
        }
        RuntimeCallArgument::Object { handle } => {
            object.insert("objectId".to_owned(), Value::String(handle.to_string()));
        }
        RuntimeCallArgument::Undefined => {}
    }
    object
}

fn serialization_options_value(options: &Option<Map<String, Value>>) -> Option<Value> {
    options
        .as_ref()
        .map(|options| Value::Object(options.clone()))
}

/// Host Runtime adapter preserving native engine semantics behind common values.
pub struct HostRuntimeBackend {
    target: Arc<dyn HostInspectorSession>,
    default_context_id: Arc<Mutex<Option<u64>>>,
    unsubscribe: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl HostRuntimeBackend {
    pub fn new(target: Arc<dyn HostInspectorSession>) -> Self {
        let default_context_id = Arc::new(Mutex::new(None));
        let observed = Arc::clone(&default_context_id);
        let unsubscribe = target.subscribe(Box::new(move |message| {
            observe_context(&observed, message);
        }));
        Self {
            target,
            default_context_id,
            unsubscribe: Mutex::new(Some(unsubscribe)),
        }
    }

    pub async fn enable(&self) -> Result<(), String> {
        self.target
            .request("Runtime.enable", Map::new())
            .await
            .map(|_| ())
    }

    pub async fn disable(&self) -> Result<(), String> {
        self.target.request("Runtime.disable", Map::new()).await?;
        *self
            .default_context_id
            .lock()
            .expect("default context lock poisoned") = None;
        Ok(())
    }

    pub async fn evaluate(
        &self,
        request: &RuntimeEvaluateRequest,
    ) -> Result<RuntimeCompletion<RuntimeBackendObjectHandle>, String> {
        let mut params = Map::new();
        params.insert(
            "expression".to_owned(),
            Value::String(request.expression.clone()),
        );
        native_context(&mut params, request.context.as_ref(), "contextId");
        optional_native_string(&mut params, "objectGroup", request.object_group.clone());
        optional_native_bool(
            &mut params,
            "includeCommandLineAPI",
            request.include_command_line_api,
        );
        optional_native_bool(&mut params, "silent", request.silent);
        optional_native_bool(&mut params, "returnByValue", request.return_by_value);
        optional_native_bool(&mut params, "generatePreview", request.generate_preview);
        optional_native_bool(&mut params, "userGesture", request.user_gesture);
        optional_native_bool(&mut params, "awaitPromise", request.await_promise);
        optional_native_bool(&mut params, "disableBreaks", request.disable_breaks);
        optional_native_bool(&mut params, "replMode", request.repl_mode);
        optional_native_bool(
            &mut params,
            "allowUnsafeEvalBlockedByCSP",
            request.allow_unsafe_eval_blocked_by_csp,
        );
        optional_native_bool(
            &mut params,
            "throwOnSideEffect",
            request.throw_on_side_effect,
        );
        optional_native_field(
            &mut params,
            "serializationOptions",
            serialization_options_value(&request.serialization_options),
        );
        optional_native_field(&mut params, "timeout", request.timeout_ms.map(Value::from));
        let response = self.target.request("Runtime.evaluate", params).await?;
        self.completion(&response).await
    }

    pub async fn get_properties(
        &self,
        request: &RuntimeGetPropertiesRequest<RuntimeBackendObjectHandle>,
    ) -> Result<RuntimeProperties<RuntimeBackendObjectHandle>, String> {
        let mut params = Map::new();
        params.insert(
            "objectId".to_owned(),
            Value::String(request.handle.to_string()),
        );
        optional_native_bool(&mut params, "ownProperties", request.own_properties);
        optional_native_bool(
            &mut params,
            "accessorPropertiesOnly",
            request.accessor_properties_only,
        );
        optional_native_bool(&mut params, "generatePreview", request.generate_preview);
        optional_native_bool(
            &mut params,
            "nonIndexedPropertiesOnly",
            request.non_indexed_properties_only,
        );
        let response = self.target.request("Runtime.getProperties", params).await?;
        self.properties(&response).await
    }

    pub async fn call_function(
        &self,
        request: &RuntimeCallFunctionRequest<RuntimeBackendObjectHandle>,
    ) -> Result<RuntimeCompletion<RuntimeBackendObjectHandle>, String> {
        let receiver = request.receiver.clone();
        let mut params = Map::new();
        params.insert(
            "functionDeclaration".to_owned(),
            Value::String(request.function_declaration.clone()),
        );
        if let Some(receiver) = &receiver {
            params.insert("objectId".to_owned(), Value::String(receiver.to_string()));
        } else {
            let context = request
                .context
                .clone()
                .or_else(|| default_context(self.current_default_context()));
            if context.is_none() {
                return Err("Host Runtime default execution context is unavailable".to_owned());
            }
            native_context(&mut params, context.as_ref(), "executionContextId");
        }
        if let Some(arguments) = &request.arguments {
            params.insert(
                "arguments".to_owned(),
                Value::Array(
                    arguments
                        .iter()
                        .map(|argument| Value::Object(to_native_argument(argument)))
                        .collect(),
                ),
            );
        }
        optional_native_string(&mut params, "objectGroup", request.object_group.clone());
        optional_native_bool(&mut params, "silent", request.silent);
        optional_native_bool(&mut params, "returnByValue", request.return_by_value);
        optional_native_bool(&mut params, "generatePreview", request.generate_preview);
        optional_native_bool(&mut params, "userGesture", request.user_gesture);
        optional_native_bool(&mut params, "awaitPromise", request.await_promise);
        optional_native_bool(
            &mut params,
            "throwOnSideEffect",
            request.throw_on_side_effect,
        );
        optional_native_field(
            &mut params,
            "serializationOptions",
            serialization_options_value(&request.serialization_options),
        );
        let response = self
            .target
            .request("Runtime.callFunctionOn", params)
            .await?;
        self.completion(&response).await
    }

    pub async fn await_promise(
        &self,
        request: &RuntimeAwaitPromiseRequest<RuntimeBackendObjectHandle>,
    ) -> Result<RuntimeCompletion<RuntimeBackendObjectHandle>, String> {
        let mut params = Map::new();
        params.insert(
            "promiseObjectId".to_owned(),
            Value::String(request.promise.to_string()),
        );
        optional_native_bool(&mut params, "returnByValue", request.return_by_value);
        optional_native_bool(&mut params, "generatePreview", request.generate_preview);
        let response = self.target.request("Runtime.awaitPromise", params).await?;
        self.completion(&response).await
    }

    pub async fn global_lexical_scope_names(
        &self,
        context: Option<&RuntimeExecutionContext>,
    ) -> Result<Vec<String>, String> {
        let mut params = Map::new();
        let fallback;
        let selected = match context {
            Some(context) => Some(context.clone()),
            None => {
                fallback = default_context(self.current_default_context());
                fallback.clone()
            }
        };
        native_context(&mut params, selected.as_ref(), "executionContextId");
        let response = self
            .target
            .request("Runtime.globalLexicalScopeNames", params)
            .await?;
        let names = response
            .get("names")
            .and_then(Value::as_array)
            .filter(|names| names.iter().all(Value::is_string))
            .ok_or_else(|| "Host Runtime returned invalid lexical scope names".to_owned())?;
        Ok(names
            .iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect())
    }

    pub async fn release_object(&self, handle: &RuntimeBackendObjectHandle) -> Result<(), String> {
        let mut params = Map::new();
        params.insert("objectId".to_owned(), Value::String(handle.to_string()));
        self.target
            .request("Runtime.releaseObject", params)
            .await
            .map(|_| ())
    }

    pub async fn release_object_group(&self, group: &str) -> Result<(), String> {
        let mut params = Map::new();
        params.insert("objectGroup".to_owned(), Value::String(group.to_owned()));
        self.target
            .request("Runtime.releaseObjectGroup", params)
            .await
            .map(|_| ())
    }

    /// Release the native-context observer owned by this backend.
    pub fn close(&self) {
        if let Some(unsubscribe) = self
            .unsubscribe
            .lock()
            .expect("unsubscribe lock poisoned")
            .take()
        {
            unsubscribe();
        }
    }

    fn current_default_context(&self) -> Option<u64> {
        *self
            .default_context_id
            .lock()
            .expect("default context lock poisoned")
    }

    /// Convert a native Runtime completion returned through another domain.
    pub async fn completion(
        &self,
        value: &Map<String, Value>,
    ) -> Result<RuntimeCompletion<RuntimeBackendObjectHandle>, String> {
        let result = value.get("result").cloned().unwrap_or(Value::Null);
        Ok(RuntimeCompletion {
            result: self.remote_object(&result).await?,
            exception_details: match value.get("exceptionDetails") {
                None | Some(Value::Null) => None,
                Some(details) => Some(self.exception_details(details).await?),
            },
        })
    }

    async fn properties(
        &self,
        value: &Map<String, Value>,
    ) -> Result<RuntimeProperties<RuntimeBackendObjectHandle>, String> {
        let result = value
            .get("result")
            .and_then(Value::as_array)
            .ok_or_else(|| "Host Runtime returned invalid properties".to_owned())?;
        let mut properties = Vec::with_capacity(result.len());
        for item in result {
            properties.push(Box::pin(self.property(item)).await?);
        }
        Ok(RuntimeProperties {
            properties,
            internal_properties: match value.get("internalProperties") {
                None | Some(Value::Null) => None,
                Some(items) => Some(Box::pin(self.internal_properties(items)).await?),
            },
            private_properties: match value.get("privateProperties") {
                None | Some(Value::Null) => None,
                Some(items) => Some(Box::pin(self.private_properties(items)).await?),
            },
            exception_details: match value.get("exceptionDetails") {
                None | Some(Value::Null) => None,
                Some(details) => Some(Box::pin(self.exception_details(details)).await?),
            },
        })
    }

    async fn property(
        &self,
        value: &Value,
    ) -> Result<RuntimePropertyDescriptor<RuntimeBackendObjectHandle>, String> {
        let record = require_native_record(value, "Host Runtime property descriptor")?;
        let name = record.get("name").and_then(Value::as_str);
        let configurable = record.get("configurable").and_then(Value::as_bool);
        let enumerable = record.get("enumerable").and_then(Value::as_bool);
        let (Some(name), Some(configurable), Some(enumerable)) = (name, configurable, enumerable)
        else {
            return Err("Host Runtime returned invalid property descriptor".to_owned());
        };
        Ok(RuntimePropertyDescriptor {
            name: name.to_owned(),
            value: match record.get("value") {
                None => None,
                Some(value) => Some(Box::pin(self.remote_object(value)).await?),
            },
            writable: record.get("writable").and_then(Value::as_bool),
            get: match record.get("get") {
                None => None,
                Some(value) => Some(Box::pin(self.remote_object(value)).await?),
            },
            set: match record.get("set") {
                None => None,
                Some(value) => Some(Box::pin(self.remote_object(value)).await?),
            },
            configurable,
            enumerable,
            was_thrown: record.get("wasThrown").and_then(Value::as_bool),
            is_own: record.get("isOwn").and_then(Value::as_bool),
            symbol: match record.get("symbol") {
                None => None,
                Some(value) => Some(Box::pin(self.remote_object(value)).await?),
            },
        })
    }

    async fn internal_properties(
        &self,
        value: &Value,
    ) -> Result<Vec<RuntimeInternalPropertyDescriptor<RuntimeBackendObjectHandle>>, String> {
        let items = value
            .as_array()
            .ok_or_else(|| "Host Runtime returned invalid internal properties".to_owned())?;
        let mut result = Vec::with_capacity(items.len());
        for item in items {
            let record = require_native_record(item, "Host Runtime internal property")?;
            let Some(name) = record.get("name").and_then(Value::as_str) else {
                return Err("Host Runtime returned invalid internal property".to_owned());
            };
            result.push(RuntimeInternalPropertyDescriptor {
                name: name.to_owned(),
                value: match record.get("value") {
                    None => None,
                    Some(value) => Some(Box::pin(self.remote_object(value)).await?),
                },
            });
        }
        Ok(result)
    }

    async fn private_properties(
        &self,
        value: &Value,
    ) -> Result<Vec<RuntimePrivatePropertyDescriptor<RuntimeBackendObjectHandle>>, String> {
        let items = value
            .as_array()
            .ok_or_else(|| "Host Runtime returned invalid private properties".to_owned())?;
        let mut result = Vec::with_capacity(items.len());
        for item in items {
            let record = require_native_record(item, "Host Runtime private property")?;
            let Some(name) = record.get("name").and_then(Value::as_str) else {
                return Err("Host Runtime returned invalid private property".to_owned());
            };
            result.push(RuntimePrivatePropertyDescriptor {
                name: name.to_owned(),
                value: match record.get("value") {
                    None => None,
                    Some(value) => Some(Box::pin(self.remote_object(value)).await?),
                },
                get: match record.get("get") {
                    None => None,
                    Some(value) => Some(Box::pin(self.remote_object(value)).await?),
                },
                set: match record.get("set") {
                    None => None,
                    Some(value) => Some(Box::pin(self.remote_object(value)).await?),
                },
            });
        }
        Ok(result)
    }

    /// Convert native exception details to the common Runtime model.
    pub async fn exception_details(
        &self,
        value: &Value,
    ) -> Result<RuntimeExceptionDetails<RuntimeBackendObjectHandle>, String> {
        let record = require_native_record(value, "Host Runtime exception details")?;
        let text = record.get("text").and_then(Value::as_str);
        let line = record.get("lineNumber").and_then(Value::as_u64);
        let column = record.get("columnNumber").and_then(Value::as_u64);
        let (Some(text), Some(line_number), Some(column_number)) = (text, line, column) else {
            return Err("Host Runtime returned invalid exception details".to_owned());
        };
        Ok(RuntimeExceptionDetails {
            text: text.to_owned(),
            line_number,
            column_number,
            url: record.get("url").and_then(Value::as_str).map(str::to_owned),
            stack_trace: match record.get("stackTrace") {
                None => None,
                Some(trace) => Some(self.stack_trace(trace)?),
            },
            exception: match record.get("exception") {
                None => None,
                Some(exception) => Some(Box::pin(self.remote_object(exception)).await?),
            },
        })
    }

    /// Convert one native RemoteObject to the common Runtime model.
    ///
    /// Fidelity note: the TypeScript spreads unrecognized native fields into the
    /// descriptor and forwards them opaquely. u046a's descriptor type is a closed
    /// struct, so fields outside the schema are dropped here; every schema field is
    /// preserved exactly.
    pub async fn remote_object(
        &self,
        value: &Value,
    ) -> Result<RuntimeRemoteObject<RuntimeBackendObjectHandle>, String> {
        let record = require_native_record(value, "Host Runtime RemoteObject")?;
        if record.get("type").is_none_or(|kind| !kind.is_string()) {
            return Err("Host Runtime returned an invalid RemoteObject".to_owned());
        }
        let mut descriptor_value = record.clone();
        descriptor_value.remove("objectId");
        // serde_json values are lossless JSON data by construction.
        let descriptor: RuntimeRemoteObjectDescriptor =
            match dsh_prelude::serde_json::from_value(Value::Object(descriptor_value)) {
                Ok(descriptor) => descriptor,
                Err(_) => return Err("Host Runtime returned an invalid RemoteObject".to_owned()),
            };
        let object_id = record.get("objectId").and_then(Value::as_str);
        let semantic_reference = match object_id {
            None => None,
            Some(object_id) => Box::pin(self.identify_object(object_id)).await,
        };
        Ok(RuntimeRemoteObject {
            descriptor,
            object: match object_id {
                None => None,
                Some(object_id) => Some(RuntimeBackendObjectReference {
                    handle: backend_handle(object_id)?,
                }),
            },
            semantic_reference,
        })
    }

    /// Convert a native stack trace while retaining native script identities.
    pub fn stack_trace(&self, value: &Value) -> Result<RuntimeStackTrace, String> {
        let record = require_native_record(value, "Host Runtime stack trace")?;
        let frames = record
            .get("callFrames")
            .and_then(Value::as_array)
            .ok_or_else(|| "Host Runtime returned an invalid stack trace".to_owned())?;
        let mut call_frames = Vec::with_capacity(frames.len());
        for frame in frames {
            let fields = require_native_record(frame, "Host Runtime call frame")?;
            let function_name = fields.get("functionName").and_then(Value::as_str);
            let url = fields.get("url").and_then(Value::as_str);
            let line = fields.get("lineNumber").and_then(Value::as_u64);
            let column = fields.get("columnNumber").and_then(Value::as_u64);
            let (Some(function_name), Some(url), Some(line_number), Some(column_number)) =
                (function_name, url, line, column)
            else {
                return Err("Host Runtime returned an invalid call frame".to_owned());
            };
            call_frames.push(RuntimeCallFrame {
                function_name: function_name.to_owned(),
                script_key: match fields.get("scriptId").and_then(Value::as_str) {
                    None => None,
                    Some(script_id) => Some(host_script_key(script_id)?),
                },
                url: url.to_owned(),
                line_number,
                column_number,
            });
        }
        Ok(RuntimeStackTrace {
            description: record
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned),
            call_frames,
            parent: match record.get("parent") {
                None => None,
                Some(parent) => Some(Box::new(self.stack_trace(parent)?)),
            },
        })
    }

    async fn identify_object(&self, object_id: &str) -> Option<InspectorObjectReference> {
        let mut params = Map::new();
        params.insert("objectId".to_owned(), Value::String(object_id.to_owned()));
        params.insert(
            "functionDeclaration".to_owned(),
            Value::String(IDENTIFY_REALM_OBJECT_FUNCTION.to_owned()),
        );
        params.insert("returnByValue".to_owned(), Value::Bool(true));
        params.insert("silent".to_owned(), Value::Bool(true));
        let response = self
            .target
            .request("Runtime.callFunctionOn", params)
            .await
            .ok()?;
        if response.get("exceptionDetails").is_some() {
            return None;
        }
        let result = response.get("result")?;
        if !is_native_record(result) {
            return None;
        }
        let reference = result.get("value")?;
        // Semantic recognition is optional metadata; preserve the Runtime value on failure.
        parse_inspector_object_reference(reference).ok()
    }
}

fn observe_context(
    default_context_id: &Arc<Mutex<Option<u64>>>,
    message: &HostInspectorNotification,
) {
    if message.method == "Runtime.executionContextCreated" {
        let context = message
            .params
            .as_ref()
            .and_then(|params| params.get("context"))
            .filter(|context| context.is_object());
        let aux_is_default = context
            .and_then(|context| context.get("auxData"))
            .filter(|aux| aux.is_object())
            .and_then(|aux| aux.get("isDefault"))
            .and_then(Value::as_bool)
            == Some(true);
        let id = context
            .and_then(|context| context.get("id"))
            .and_then(Value::as_u64);
        if aux_is_default {
            if let Some(id) = id {
                *default_context_id
                    .lock()
                    .expect("default context lock poisoned") = Some(id);
            }
        }
        return;
    }
    if message.method != "Runtime.executionContextDestroyed" {
        return;
    }
    let destroyed = message
        .params
        .as_ref()
        .and_then(|params| params.get("executionContextId"))
        .and_then(Value::as_u64);
    let mut guard = default_context_id
        .lock()
        .expect("default context lock poisoned");
    if destroyed.is_some() && destroyed == *guard {
        *guard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::collections::VecDeque;
    use std::sync::Mutex as StdMutex;

    struct MockSession {
        responses: StdMutex<VecDeque<Result<Map<String, Value>, String>>>,
        requests: StdMutex<Vec<(String, Map<String, Value>)>>,
        listeners: StdMutex<Vec<Box<dyn Fn(&HostInspectorNotification) + Send + Sync>>>,
    }

    impl MockSession {
        fn new() -> Self {
            Self {
                responses: StdMutex::new(VecDeque::new()),
                requests: StdMutex::new(Vec::new()),
                listeners: StdMutex::new(Vec::new()),
            }
        }

        fn push_response(&self, value: Value) {
            self.responses
                .lock()
                .unwrap()
                .push_back(Ok(value.as_object().cloned().unwrap_or_default()));
        }

        fn notify(&self, method: &str, params: Value) {
            let notification = HostInspectorNotification {
                method: method.to_owned(),
                params: params.as_object().cloned(),
            };
            for listener in self.listeners.lock().unwrap().iter() {
                listener(&notification);
            }
        }
    }

    #[async_trait]
    impl HostInspectorSession for MockSession {
        async fn request(
            &self,
            method: &str,
            params: Map<String, Value>,
        ) -> Result<Map<String, Value>, String> {
            self.requests
                .lock()
                .unwrap()
                .push((method.to_owned(), params));
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Ok(Map::new()))
        }

        fn subscribe(
            &self,
            listener: Box<dyn Fn(&HostInspectorNotification) + Send + Sync>,
        ) -> Box<dyn FnOnce() + Send> {
            self.listeners.lock().unwrap().push(listener);
            Box::new(|| {})
        }
    }

    fn number_object(value: f64) -> Value {
        json!({ "type": "number", "value": value })
    }

    #[tokio::test]
    async fn evaluate_forwards_exact_native_fields() {
        let session = Arc::new(MockSession::new());
        session.push_response(json!({ "result": number_object(2.0) }));
        let backend = HostRuntimeBackend::new(session.clone());
        let request: RuntimeEvaluateRequest = dsh_prelude::serde_json::from_value(json!({
            "expression": "1 + 1",
            "returnByValue": true,
            "timeoutMs": 250
        }))
        .unwrap();
        let completion = backend.evaluate(&request).await.unwrap();
        assert_eq!(completion.result.descriptor.value, Some(json!(2.0)));
        let (method, params) = session.requests.lock().unwrap().first().cloned().unwrap();
        assert_eq!(method, "Runtime.evaluate");
        assert_eq!(params.get("expression"), Some(&json!("1 + 1")));
        assert_eq!(params.get("returnByValue"), Some(&json!(true)));
        assert_eq!(params.get("timeout"), Some(&json!(250.0)));
        assert!(!params.contains_key("objectGroup"));
    }

    #[tokio::test]
    async fn call_function_requires_a_context_without_receiver() {
        let session = Arc::new(MockSession::new());
        let backend = HostRuntimeBackend::new(session.clone());
        let request = RuntimeCallFunctionRequest {
            function_declaration: "function f() {}".to_owned(),
            context: None,
            receiver: None,
            arguments: None,
            object_group: None,
            silent: None,
            return_by_value: None,
            generate_preview: None,
            user_gesture: None,
            await_promise: None,
            throw_on_side_effect: None,
            serialization_options: None,
        };
        assert_eq!(
            backend.call_function(&request).await.unwrap_err(),
            "Host Runtime default execution context is unavailable"
        );
    }

    #[tokio::test]
    async fn call_function_uses_default_context_observed_from_notifications() {
        let session = Arc::new(MockSession::new());
        let backend = HostRuntimeBackend::new(session.clone());
        session.notify(
            "Runtime.executionContextCreated",
            json!({ "context": { "id": 7, "auxData": { "isDefault": true } } }),
        );
        session.push_response(json!({ "result": { "type": "undefined" } }));
        let request = RuntimeCallFunctionRequest {
            function_declaration: "function f() {}".to_owned(),
            context: None,
            receiver: None,
            arguments: None,
            object_group: None,
            silent: None,
            return_by_value: None,
            generate_preview: None,
            user_gesture: None,
            await_promise: None,
            throw_on_side_effect: None,
            serialization_options: None,
        };
        backend.call_function(&request).await.unwrap();
        let (_, params) = session.requests.lock().unwrap().first().cloned().unwrap();
        assert_eq!(params.get("executionContextId"), Some(&json!(7)));
        // Destroying the default context clears it again.
        session.notify(
            "Runtime.executionContextDestroyed",
            json!({ "executionContextId": 7 }),
        );
        assert!(backend.current_default_context().is_none());
    }

    #[tokio::test]
    async fn remote_object_converts_native_handle_and_identifies_semantics() {
        let session = Arc::new(MockSession::new());
        // Response for the identify call issued inside remoteObject conversion.
        session.push_response(json!({
            "result": { "type": "string", "value": { "registryId": "registry", "handle": "handle" } }
        }));
        let backend = HostRuntimeBackend::new(session.clone());
        let object = backend
            .remote_object(&json!({
                "type": "object",
                "objectId": "obj-1",
                "className": "Object",
                "description": "Object"
            }))
            .await
            .unwrap();
        assert_eq!(object.object.unwrap().handle.as_str(), "obj-1");
        assert_eq!(
            object.semantic_reference.unwrap().registry_id.as_str(),
            "registry"
        );
        let (method, params) = session.requests.lock().unwrap().first().cloned().unwrap();
        assert_eq!(method, "Runtime.callFunctionOn");
        assert_eq!(
            params.get("functionDeclaration"),
            Some(&json!(IDENTIFY_REALM_OBJECT_FUNCTION))
        );
    }

    #[tokio::test]
    async fn identify_failure_preserves_the_remote_object() {
        let session = Arc::new(MockSession::new());
        session
            .responses
            .lock()
            .unwrap()
            .push_back(Err("native failure".to_owned()));
        let backend = HostRuntimeBackend::new(session.clone());
        let object = backend
            .remote_object(&json!({ "type": "object", "objectId": "obj-2" }))
            .await
            .unwrap();
        assert!(object.semantic_reference.is_none());
    }

    #[test]
    fn stack_trace_converts_script_ids_to_keys() {
        let session = Arc::new(MockSession::new());
        let backend = HostRuntimeBackend::new(session);
        let trace = backend
            .stack_trace(&json!({
                "callFrames": [{
                    "functionName": "f",
                    "scriptId": "42",
                    "url": "https://x.test/y.js",
                    "lineNumber": 1,
                    "columnNumber": 2
                }]
            }))
            .unwrap();
        assert_eq!(
            trace.call_frames[0].script_key.as_ref().unwrap().as_str(),
            "42"
        );
    }

    #[tokio::test]
    async fn get_properties_reads_internal_and_private_properties() {
        let session = Arc::new(MockSession::new());
        session.push_response(json!({
            "result": [{
                "name": "x",
                "configurable": true,
                "enumerable": true,
                "writable": true,
                "value": { "type": "number", "value": 1 }
            }],
            "internalProperties": [
                { "name": "[[Prototype]]", "value": { "type": "object", "objectId": "p" } }
            ]
        }));
        // Identify call for the internal property object.
        session
            .responses
            .lock()
            .unwrap()
            .push_back(Err("unavailable".to_owned()));
        let backend = HostRuntimeBackend::new(session.clone());
        let request = RuntimeGetPropertiesRequest {
            handle: RuntimeBackendObjectHandle::new("obj").unwrap(),
            own_properties: None,
            accessor_properties_only: None,
            generate_preview: None,
            non_indexed_properties_only: None,
        };
        let properties = backend.get_properties(&request).await.unwrap();
        assert_eq!(properties.properties.len(), 1);
        assert_eq!(properties.properties[0].name, "x");
        assert_eq!(
            properties.internal_properties.unwrap()[0].name,
            "[[Prototype]]"
        );
    }

    #[test]
    fn property_descriptor_requires_core_fields() {
        let session = Arc::new(MockSession::new());
        let backend = HostRuntimeBackend::new(session);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        assert_eq!(
            runtime
                .block_on(backend.property(&json!({ "name": "x" })))
                .unwrap_err(),
            "Host Runtime returned invalid property descriptor"
        );
    }
}
