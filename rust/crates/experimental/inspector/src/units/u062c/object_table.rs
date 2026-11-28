//! Per-CDP-connection routing and projection for every realm's Runtime objects.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_prelude::serde_json::{Map, Value, json};

use crate::units::u046a::cdp::{
    RuntimeCompletion, RuntimeExceptionDetails, RuntimeInternalPropertyDescriptor,
    RuntimePrivatePropertyDescriptor, RuntimeProperties, RuntimePropertyDescriptor,
    RuntimeRemoteObject, RuntimeStackTrace,
};
use crate::units::u046a::cordis::InspectorObjectReference;
use crate::units::u046a::ids::RuntimeBackendObjectHandle;

use super::realm::{
    InspectorRealmContext, InspectorRealmDescriptor, InspectorRealmSession,
    RuntimeConsoleBackendEvent,
};

/// Object retained behind one connection-local CDP object id.
#[derive(Clone)]
pub struct RuntimeObjectRoute {
    pub realm: Arc<dyn InspectorRealmSession>,
    pub handle: RuntimeBackendObjectHandle,
    pub group: Option<String>,
}

/// Semantic presentation applied when an object belongs to a projected node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeObjectPresentation {
    pub subtype: String,
    pub class_name: String,
    pub description: String,
}

/// Observer of newly exposed Runtime object ids.
pub type RuntimeObjectObserver = Arc<
    dyn Fn(
            &str,
            &InspectorRealmDescriptor,
            &InspectorObjectReference,
            Option<&str>,
        ) -> Option<RuntimeObjectPresentation>
        + Send
        + Sync,
>;

/// One CDP notification projected from a realm Console event.
#[derive(Clone, Debug, PartialEq)]
pub struct CdpRuntimeEvent {
    pub method: &'static str,
    pub params: Map<String, Value>,
}

/// Maps every realm's backend handles to object ids scoped to one CDP connection.
pub struct RuntimeObjectTable {
    routes: HashMap<String, RuntimeObjectRoute>,
    next_object_id: u64,
    next_exception_id: u64,
    observer: Option<RuntimeObjectObserver>,
    connection_id: String,
}

impl RuntimeObjectTable {
    pub fn new(connection_id: impl Into<String>) -> Self {
        Self {
            routes: HashMap::new(),
            next_object_id: 1,
            next_exception_id: 1,
            observer: None,
            connection_id: connection_id.into(),
        }
    }

    /// Install Cordis object recognition after Runtime and DOM sessions are assembled.
    pub fn set_observer(&mut self, observer: RuntimeObjectObserver) {
        self.observer = Some(observer);
    }

    /// Resolve one connection-local object id.
    pub fn resolve(&self, object_id: &str) -> Option<RuntimeObjectRoute> {
        self.routes.get(object_id).cloned()
    }

    /// Convert a realm completion to CDP fields.
    pub fn completion(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        value: &RuntimeCompletion,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let mut output = Map::new();
        output.insert(
            "result".to_owned(),
            Value::Object(self.remote(realm, &value.result, group)),
        );
        if let Some(details) = &value.exception_details {
            output.insert(
                "exceptionDetails".to_owned(),
                Value::Object(self.exception(realm, details, group)),
            );
        }
        output
    }

    /// Convert realm property descriptors to CDP fields.
    pub fn properties(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        value: &RuntimeProperties,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let mut output = Map::new();
        output.insert(
            "result".to_owned(),
            Value::Array(
                value
                    .properties
                    .iter()
                    .map(|property| Value::Object(self.property(realm, property, group)))
                    .collect(),
            ),
        );
        if let Some(properties) = &value.internal_properties {
            output.insert(
                "internalProperties".to_owned(),
                Value::Array(
                    properties
                        .iter()
                        .map(|property| {
                            Value::Object(self.internal_property(realm, property, group))
                        })
                        .collect(),
                ),
            );
        }
        if let Some(properties) = &value.private_properties {
            output.insert(
                "privateProperties".to_owned(),
                Value::Array(
                    properties
                        .iter()
                        .map(|property| {
                            Value::Object(self.private_property(realm, property, group))
                        })
                        .collect(),
                ),
            );
        }
        if let Some(details) = &value.exception_details {
            output.insert(
                "exceptionDetails".to_owned(),
                Value::Object(self.exception(realm, details, group)),
            );
        }
        output
    }

    /// Project one realm Console event to a CDP Runtime notification.
    pub fn console_event(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        value: &RuntimeConsoleBackendEvent,
    ) -> CdpRuntimeEvent {
        match value {
            RuntimeConsoleBackendEvent::ConsoleApi {
                kind,
                arguments,
                timestamp,
                context_id,
                stack_trace,
            } => {
                let fallback_context = synthetic_context_id(realm);
                let context_id = context_id.or(fallback_context);
                let mut params = Map::new();
                params.insert(
                    "type".to_owned(),
                    dsh_prelude::serde_json::to_value(kind)
                        .expect("console type serialization is infallible"),
                );
                params.insert(
                    "args".to_owned(),
                    Value::Array(
                        arguments
                            .iter()
                            .map(|argument| {
                                Value::Object(self.remote(realm, argument, Some("console")))
                            })
                            .collect(),
                    ),
                );
                params.insert("timestamp".to_owned(), json!(timestamp));
                if let Some(context_id) = context_id {
                    params.insert("executionContextId".to_owned(), json!(context_id));
                }
                if let Some(stack) = stack_trace {
                    params.insert(
                        "stackTrace".to_owned(),
                        Value::Object(cdp_stack_trace(stack)),
                    );
                }
                CdpRuntimeEvent {
                    method: "Runtime.consoleAPICalled",
                    params,
                }
            }
            RuntimeConsoleBackendEvent::Exception {
                timestamp,
                context_id,
                details,
            } => {
                let fallback_context = synthetic_context_id(realm);
                let context_id = context_id.or(fallback_context);
                let mut exception = self.exception(realm, details, Some("console"));
                if let Some(context_id) = context_id {
                    exception.insert("executionContextId".to_owned(), json!(context_id));
                }
                let mut params = Map::new();
                params.insert("timestamp".to_owned(), json!(timestamp));
                params.insert("exceptionDetails".to_owned(), Value::Object(exception));
                CdpRuntimeEvent {
                    method: "Runtime.exceptionThrown",
                    params,
                }
            }
        }
    }

    /// List realm sessions retaining at least one object in a group.
    pub fn realms_in_group(&self, group: &str) -> Vec<Arc<dyn InspectorRealmSession>> {
        let mut seen = HashSet::new();
        let mut realms = Vec::new();
        for route in self.routes.values() {
            if route.group.as_deref() == Some(group) && seen.insert(route.realm.session_key()) {
                realms.push(route.realm.clone());
            }
        }
        realms
    }

    /// Forget one externally visible object id.
    pub fn release(&mut self, object_id: &str) {
        self.routes.remove(object_id);
    }

    /// Forget all ids retained under one object group.
    pub fn release_group(&mut self, group: &str) {
        self.routes
            .retain(|_, route| route.group.as_deref() != Some(group));
    }

    /// Forget every object owned by one closed realm session.
    pub fn release_realm(&mut self, realm: &Arc<dyn InspectorRealmSession>) {
        let key = realm.session_key();
        self.routes
            .retain(|_, route| route.realm.session_key() != key);
    }

    /// Forget every object exposed on this DevTools connection.
    pub fn clear(&mut self) {
        self.routes.clear();
    }

    /// Project one common Runtime value and retain its backend handle for this connection.
    pub fn remote(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        value: &RuntimeRemoteObject,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let object_id = value
            .object
            .as_ref()
            .map(|object| self.expose(realm, object.handle.clone(), group));
        let presentation = match (&object_id, &value.semantic_reference, &self.observer) {
            (Some(object_id), Some(reference), Some(observer)) => {
                observer(object_id, &realm.descriptor(), reference, group)
            }
            _ => None,
        };
        let mut output = match dsh_prelude::serde_json::to_value(&value.descriptor)
            .expect("remote object descriptors serialize")
        {
            Value::Object(object) => object,
            _ => unreachable!(),
        };
        if let Some(presentation) = presentation {
            output.insert("subtype".to_owned(), Value::String(presentation.subtype));
            output.insert(
                "className".to_owned(),
                Value::String(presentation.class_name),
            );
            output.insert(
                "description".to_owned(),
                Value::String(presentation.description),
            );
        }
        if let Some(object_id) = object_id {
            output.insert("objectId".to_owned(), Value::String(object_id));
        }
        output
    }

    fn property(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        property: &RuntimePropertyDescriptor,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let mut output = Map::new();
        output.insert("name".to_owned(), Value::String(property.name.clone()));
        if let Some(value) = &property.value {
            output.insert(
                "value".to_owned(),
                Value::Object(self.remote(realm, value, group)),
            );
        }
        if let Some(writable) = property.writable {
            output.insert("writable".to_owned(), Value::Bool(writable));
        }
        if let Some(get) = &property.get {
            output.insert(
                "get".to_owned(),
                Value::Object(self.remote(realm, get, group)),
            );
        }
        if let Some(set) = &property.set {
            output.insert(
                "set".to_owned(),
                Value::Object(self.remote(realm, set, group)),
            );
        }
        output.insert(
            "configurable".to_owned(),
            Value::Bool(property.configurable),
        );
        output.insert("enumerable".to_owned(), Value::Bool(property.enumerable));
        if let Some(was_thrown) = property.was_thrown {
            output.insert("wasThrown".to_owned(), Value::Bool(was_thrown));
        }
        if let Some(is_own) = property.is_own {
            output.insert("isOwn".to_owned(), Value::Bool(is_own));
        }
        if let Some(symbol) = &property.symbol {
            output.insert(
                "symbol".to_owned(),
                Value::Object(self.remote(realm, symbol, group)),
            );
        }
        output
    }

    fn internal_property(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        property: &RuntimeInternalPropertyDescriptor,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let mut output = Map::new();
        output.insert("name".to_owned(), Value::String(property.name.clone()));
        if let Some(value) = &property.value {
            output.insert(
                "value".to_owned(),
                Value::Object(self.remote(realm, value, group)),
            );
        }
        output
    }

    fn private_property(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        property: &RuntimePrivatePropertyDescriptor,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let mut output = Map::new();
        output.insert("name".to_owned(), Value::String(property.name.clone()));
        if let Some(value) = &property.value {
            output.insert(
                "value".to_owned(),
                Value::Object(self.remote(realm, value, group)),
            );
        }
        if let Some(get) = &property.get {
            output.insert(
                "get".to_owned(),
                Value::Object(self.remote(realm, get, group)),
            );
        }
        if let Some(set) = &property.set {
            output.insert(
                "set".to_owned(),
                Value::Object(self.remote(realm, set, group)),
            );
        }
        output
    }

    fn exception(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        details: &RuntimeExceptionDetails,
        group: Option<&str>,
    ) -> Map<String, Value> {
        let mut output = Map::new();
        output.insert("text".to_owned(), Value::String(details.text.clone()));
        output.insert("lineNumber".to_owned(), json!(details.line_number));
        output.insert("columnNumber".to_owned(), json!(details.column_number));
        if let Some(url) = &details.url {
            output.insert("url".to_owned(), Value::String(url.clone()));
        }
        output.insert("exceptionId".to_owned(), json!(self.next_exception_id));
        self.next_exception_id += 1;
        if let InspectorRealmContext::Synthetic { id, .. } = realm.context() {
            output.insert("executionContextId".to_owned(), json!(id));
        }
        if let Some(stack) = &details.stack_trace {
            output.insert(
                "stackTrace".to_owned(),
                Value::Object(cdp_stack_trace(stack)),
            );
        }
        if let Some(exception) = &details.exception {
            output.insert(
                "exception".to_owned(),
                Value::Object(self.remote(realm, exception, group)),
            );
        }
        output
    }

    fn expose(
        &mut self,
        realm: &Arc<dyn InspectorRealmSession>,
        handle: RuntimeBackendObjectHandle,
        group: Option<&str>,
    ) -> String {
        let object_id = format!("runtime:{}:{}", self.connection_id, self.next_object_id);
        self.next_object_id += 1;
        self.routes.insert(
            object_id.clone(),
            RuntimeObjectRoute {
                realm: realm.clone(),
                handle,
                group: group.map(str::to_owned),
            },
        );
        object_id
    }
}

fn synthetic_context_id(realm: &Arc<dyn InspectorRealmSession>) -> Option<i64> {
    match realm.context() {
        InspectorRealmContext::Synthetic { id, .. } => Some(id),
        InspectorRealmContext::Native => None,
    }
}

fn cdp_stack_trace(stack: &RuntimeStackTrace) -> Map<String, Value> {
    let mut output = Map::new();
    if let Some(description) = &stack.description {
        output.insert("description".to_owned(), Value::String(description.clone()));
    }
    output.insert(
        "callFrames".to_owned(),
        Value::Array(
            stack
                .call_frames
                .iter()
                .map(|frame| {
                    json!({
                        "functionName": frame.function_name,
                        "scriptId": frame.script_key.as_ref().map(|key| key.as_str()).unwrap_or("0"),
                        "url": frame.url,
                        "lineNumber": frame.line_number,
                        "columnNumber": frame.column_number,
                    })
                })
                .collect(),
        ),
    );
    if let Some(parent) = &stack.parent {
        output.insert("parent".to_owned(), Value::Object(cdp_stack_trace(parent)));
    }
    output
}
