//! Client-local object handles and CDP-compatible RemoteObject serialization.
//!
//! The browser oracle stores live JavaScript object references directly. Rust cannot hold a
//! browser object without a JavaScript embedding, so this module uses an explicit immutable
//! mirror (`ClientJsValue`) supplied by a realm bridge. The handle lifecycle, grouping,
//! allocation rollback, byte-safe remote descriptors, previews, class/subtype metadata, and
//! property enumeration semantics are native and exact; the narrow missing integration hook is
//! only the bridge that produces these mirrors from a live JS engine.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use dsh_prelude::serde_json::{self, Map, Value};

use crate::units::u046a::cdp::{
    ClientRuntimeRemoteObject, RuntimeBackendObjectReference, RuntimeObjectPreview,
    RuntimePropertyPreview, RuntimePropertyPreviewType, RuntimeRemoteObjectDescriptor,
    RuntimeRemoteObjectSubtype, RuntimeRemoteObjectType,
};
use crate::units::u046a::cordis::InspectorObjectReference;
use crate::units::u046a::ids::ClientRemoteObjectHandle;

const MAX_CLASS_PROTOTYPE_DEPTH: usize = 32;
const MAX_PREVIEW_PROPERTIES: usize = 5;

/// Failure returned through the typed Client Runtime error outcome.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientRuntimeExecutionError {
    pub code: crate::units::u046a::cdp::ClientRuntimeErrorCode,
    pub message: String,
}

impl ClientRuntimeExecutionError {
    pub fn new(
        code: crate::units::u046a::cdp::ClientRuntimeErrorCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ClientRuntimeExecutionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ClientRuntimeExecutionError {}

/// Immutable mirror of one JavaScript value visible to the injected Client runtime.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientJsValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    BigInt(String),
    Symbol { description: Option<String> },
    Function(ClientJsFunction),
    Object(Arc<ClientJsObject>),
}

impl ClientJsValue {
    pub fn object(object: ClientJsObject) -> Self {
        Self::Object(Arc::new(object))
    }

    pub fn is_object_like(&self) -> bool {
        matches!(
            self,
            Self::Object(_) | Self::Function(_) | Self::Symbol { .. }
        )
    }
}

/// Function metadata needed for CDP display without invoking user code.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientJsFunction {
    pub name: String,
    pub source: String,
    pub properties: Vec<ClientJsProperty>,
    pub prototype: Option<Arc<ClientJsObject>>,
    pub semantic_reference: Option<InspectorObjectReference>,
}

/// One mirrored object. Property order is the host's `Reflect.ownKeys` order.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientJsObject {
    /// Realm-local identity, used only to preserve reference identity in mirrors.
    pub identity: u64,
    pub class_name: String,
    pub subtype: Option<RuntimeRemoteObjectSubtype>,
    pub description: Option<String>,
    pub properties: Vec<ClientJsProperty>,
    pub prototype: Option<Arc<ClientJsObject>>,
    pub semantic_reference: Option<InspectorObjectReference>,
}

impl ClientJsObject {
    pub fn plain(identity: u64, properties: Vec<ClientJsProperty>) -> Self {
        Self {
            identity,
            class_name: "Object".to_owned(),
            subtype: None,
            description: None,
            properties,
            prototype: None,
            semantic_reference: None,
        }
    }
}

/// JavaScript property descriptor mirror. Accessors are never invoked during inspection.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientJsProperty {
    pub name: String,
    pub enumerable: bool,
    pub configurable: bool,
    pub symbol: Option<String>,
    pub kind: ClientJsPropertyKind,
}

impl ClientJsProperty {
    pub fn data(name: impl Into<String>, value: ClientJsValue) -> Self {
        Self {
            name: name.into(),
            enumerable: true,
            configurable: true,
            symbol: None,
            kind: ClientJsPropertyKind::Data {
                value,
                writable: true,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientJsPropertyKind {
    Data {
        value: ClientJsValue,
        writable: bool,
    },
    Accessor {
        get: Option<ClientJsFunction>,
        set: Option<ClientJsFunction>,
    },
}

/// Opaque set of handles allocated by one Client Runtime operation.
pub type ClientObjectAllocation = u64;

/// Serialization choices inherited by child RemoteObjects.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClientRuntimeObjectOptions {
    pub group: Option<String>,
    pub generate_preview: Option<bool>,
    pub return_by_value: Option<bool>,
}

#[derive(Clone, Debug)]
struct StoredObject {
    value: ClientJsValue,
    group: Option<String>,
}

/// Per-DevTools-session owner of all live Client object references.
pub struct ClientObjectStore {
    objects: HashMap<ClientRemoteObjectHandle, StoredObject>,
    groups: HashMap<String, HashSet<ClientRemoteObjectHandle>>,
    allocations: HashMap<ClientObjectAllocation, HashSet<ClientRemoteObjectHandle>>,
    next_ordinal: u64,
    next_allocation: u64,
    max_objects: usize,
}

impl ClientObjectStore {
    pub fn new(max_objects: usize) -> Self {
        Self {
            objects: HashMap::new(),
            groups: HashMap::new(),
            allocations: HashMap::new(),
            next_ordinal: 1,
            next_allocation: 1,
            max_objects,
        }
    }

    /// Start tracking handles allocated by one independently settling operation.
    pub fn begin_allocation(&mut self) -> ClientObjectAllocation {
        let allocation = self.next_allocation;
        self.next_allocation += 1;
        self.allocations.insert(allocation, HashSet::new());
        allocation
    }

    /// Keep an operation's handles and release its allocation bookkeeping.
    pub fn commit_allocation(&mut self, allocation: ClientObjectAllocation) {
        self.allocations.remove(&allocation);
    }

    /// Resolve one handle or fail without exposing another session's objects.
    pub fn get(
        &self,
        handle: &ClientRemoteObjectHandle,
    ) -> Result<ClientJsValue, ClientRuntimeExecutionError> {
        self.objects
            .get(handle)
            .map(|object| object.value.clone())
            .ok_or_else(|| {
                ClientRuntimeExecutionError::new(
                    crate::units::u046a::cdp::ClientRuntimeErrorCode::ObjectNotFound,
                    "Client RemoteObject was released",
                )
            })
    }

    /// Read the object group inherited by values reached through one handle.
    pub fn group(
        &self,
        handle: &ClientRemoteObjectHandle,
    ) -> Result<Option<String>, ClientRuntimeExecutionError> {
        self.objects
            .get(handle)
            .map(|object| object.group.clone())
            .ok_or_else(|| {
                ClientRuntimeExecutionError::new(
                    crate::units::u046a::cdp::ClientRuntimeErrorCode::ObjectNotFound,
                    "Client RemoteObject was released",
                )
            })
    }

    /// Convert a live mirror value to the JSON-safe RemoteObject protocol.
    pub fn serialize(
        &mut self,
        value: &ClientJsValue,
        options: &ClientRuntimeObjectOptions,
        allocation: Option<ClientObjectAllocation>,
    ) -> Result<ClientRuntimeRemoteObject, ClientRuntimeExecutionError> {
        if let Some(primitive) = serialize_primitive(value) {
            return Ok(primitive);
        }
        if options.return_by_value == Some(true) {
            return Ok(ClientRuntimeRemoteObject {
                descriptor: RuntimeRemoteObjectDescriptor {
                    kind: if matches!(value, ClientJsValue::Function(_)) {
                        RuntimeRemoteObjectType::Function
                    } else {
                        RuntimeRemoteObjectType::Object
                    },
                    subtype: None,
                    class_name: None,
                    value: Some(serialize_by_value(value)?),
                    unserializable_value: None,
                    description: Some(describe(value)),
                    preview: None,
                },
                object: None,
                semantic_reference: None,
            });
        }
        let kind = match value {
            ClientJsValue::Function(_) => RuntimeRemoteObjectType::Function,
            ClientJsValue::Symbol { .. } => RuntimeRemoteObjectType::Symbol,
            _ => RuntimeRemoteObjectType::Object,
        };
        let subtype = if kind == RuntimeRemoteObjectType::Object {
            subtype_of(value)
        } else {
            None
        };
        let preview =
            if options.generate_preview == Some(true) && kind == RuntimeRemoteObjectType::Object {
                Some(build_preview(value, kind, subtype))
            } else {
                None
            };
        let handle = self.register(value.clone(), options.group.clone(), allocation)?;
        Ok(ClientRuntimeRemoteObject {
            descriptor: RuntimeRemoteObjectDescriptor {
                kind,
                subtype,
                class_name: Some(class_name(value)),
                value: None,
                unserializable_value: None,
                description: Some(describe(value)),
                preview,
            },
            object: Some(RuntimeBackendObjectReference { handle }),
            semantic_reference: semantic_reference(value),
        })
    }

    /// Release exactly one handle. Releasing an unknown handle is idempotent.
    pub fn release(&mut self, handle: &ClientRemoteObjectHandle) {
        let Some(object) = self.objects.remove(handle) else {
            return;
        };
        if let Some(group) = object.group {
            if let Some(members) = self.groups.get_mut(&group) {
                members.remove(handle);
                if members.is_empty() {
                    self.groups.remove(&group);
                }
            }
        }
        for handles in self.allocations.values_mut() {
            handles.remove(handle);
        }
    }

    /// Release every handle in one DevTools object group.
    pub fn release_group(&mut self, group: &str) {
        let Some(members) = self.groups.remove(group) else {
            return;
        };
        for handle in members {
            self.objects.remove(&handle);
            for handles in self.allocations.values_mut() {
                handles.remove(&handle);
            }
        }
    }

    /// Discard exactly the handles allocated by one failed operation.
    pub fn rollback(&mut self, allocation: ClientObjectAllocation) {
        let Some(handles) = self.allocations.remove(&allocation) else {
            return;
        };
        for handle in handles {
            self.release(&handle);
        }
    }

    /// Release the whole DevTools session.
    pub fn clear(&mut self) {
        self.objects.clear();
        self.groups.clear();
        self.allocations.clear();
    }

    /// Number of live retained handles, exposed for bounded-resource diagnostics.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    fn register(
        &mut self,
        value: ClientJsValue,
        group: Option<String>,
        allocation: Option<ClientObjectAllocation>,
    ) -> Result<ClientRemoteObjectHandle, ClientRuntimeExecutionError> {
        if self.objects.len() >= self.max_objects {
            return Err(ClientRuntimeExecutionError::new(
                crate::units::u046a::cdp::ClientRuntimeErrorCode::ResultTooLarge,
                format!(
                    "Client Runtime retained-object limit {} reached",
                    self.max_objects
                ),
            ));
        }
        let ordinal = self.next_ordinal;
        self.next_ordinal += 1;
        let handle =
            ClientRemoteObjectHandle::new(format!("object-{ordinal}")).map_err(|error| {
                ClientRuntimeExecutionError::new(
                    crate::units::u046a::cdp::ClientRuntimeErrorCode::InternalError,
                    error,
                )
            })?;
        self.objects.insert(
            handle.clone(),
            StoredObject {
                value,
                group: group.clone(),
            },
        );
        if let Some(allocation) = allocation {
            if let Some(handles) = self.allocations.get_mut(&allocation) {
                handles.insert(handle.clone());
            }
        }
        if let Some(group) = group {
            self.groups.entry(group).or_default().insert(handle.clone());
        }
        Ok(handle)
    }
}

/// Serialize primitive JavaScript values exactly as the CDP bridge does.
pub fn serialize_primitive(value: &ClientJsValue) -> Option<ClientRuntimeRemoteObject> {
    let descriptor = match value {
        ClientJsValue::Undefined => RuntimeRemoteObjectDescriptor {
            kind: RuntimeRemoteObjectType::Undefined,
            subtype: None,
            class_name: None,
            value: None,
            unserializable_value: None,
            description: None,
            preview: None,
        },
        ClientJsValue::Null => RuntimeRemoteObjectDescriptor {
            kind: RuntimeRemoteObjectType::Object,
            subtype: Some(RuntimeRemoteObjectSubtype::Null),
            class_name: None,
            value: Some(Value::Null),
            unserializable_value: None,
            description: None,
            preview: None,
        },
        ClientJsValue::String(text) => RuntimeRemoteObjectDescriptor {
            kind: RuntimeRemoteObjectType::String,
            subtype: None,
            class_name: None,
            value: Some(Value::String(text.clone())),
            unserializable_value: None,
            description: None,
            preview: None,
        },
        ClientJsValue::Boolean(boolean) => RuntimeRemoteObjectDescriptor {
            kind: RuntimeRemoteObjectType::Boolean,
            subtype: None,
            class_name: None,
            value: Some(Value::Bool(*boolean)),
            unserializable_value: None,
            description: None,
            preview: None,
        },
        ClientJsValue::BigInt(integer) => {
            let text = format!("{integer}n");
            RuntimeRemoteObjectDescriptor {
                kind: RuntimeRemoteObjectType::Bigint,
                subtype: None,
                class_name: None,
                value: None,
                unserializable_value: Some(text.clone()),
                description: Some(text),
                preview: None,
            }
        }
        ClientJsValue::Number(number) => {
            if number.is_finite() && !(*number == 0.0 && number.is_sign_negative()) {
                return Some(ClientRuntimeRemoteObject {
                    descriptor: RuntimeRemoteObjectDescriptor {
                        kind: RuntimeRemoteObjectType::Number,
                        subtype: None,
                        class_name: None,
                        value: Some(serde_json::json!(number)),
                        unserializable_value: None,
                        description: Some(java_script_number(*number)),
                        preview: None,
                    },
                    object: None,
                    semantic_reference: None,
                });
            }
            let text = if *number == 0.0 && number.is_sign_negative() {
                "-0".to_owned()
            } else if number.is_nan() {
                "NaN".to_owned()
            } else if number.is_sign_positive() {
                "Infinity".to_owned()
            } else {
                "-Infinity".to_owned()
            };
            RuntimeRemoteObjectDescriptor {
                kind: RuntimeRemoteObjectType::Number,
                subtype: None,
                class_name: None,
                value: None,
                unserializable_value: Some(text.clone()),
                description: Some(text),
                preview: None,
            }
        }
        _ => return None,
    };
    Some(ClientRuntimeRemoteObject {
        descriptor,
        object: None,
        semantic_reference: None,
    })
}

/// JSON.stringify/parse equivalent for the mirror value set.
pub fn serialize_by_value(value: &ClientJsValue) -> Result<Value, ClientRuntimeExecutionError> {
    json_by_value(value, None).ok_or_else(|| {
        ClientRuntimeExecutionError::new(
            crate::units::u046a::cdp::ClientRuntimeErrorCode::Unsupported,
            "Value cannot be returned by value",
        )
    })
}

fn json_by_value(value: &ClientJsValue, array_element: Option<bool>) -> Option<Value> {
    match value {
        ClientJsValue::Undefined | ClientJsValue::Function(_) | ClientJsValue::Symbol { .. } => {
            if array_element == Some(true) {
                Some(Value::Null)
            } else {
                None
            }
        }
        ClientJsValue::Null => Some(Value::Null),
        ClientJsValue::Boolean(boolean) => Some(Value::Bool(*boolean)),
        ClientJsValue::Number(number) => {
            if number.is_finite() {
                Some(serde_json::json!(number))
            } else {
                Some(Value::Null)
            }
        }
        ClientJsValue::String(text) => Some(Value::String(text.clone())),
        ClientJsValue::BigInt(_) => None,
        ClientJsValue::Object(object) => {
            let mut result = Map::new();
            for property in &object.properties {
                if !property.enumerable || property.symbol.is_some() {
                    continue;
                }
                let ClientJsPropertyKind::Data { value, .. } = &property.kind else {
                    continue;
                };
                if let Some(json) = json_by_value(value, Some(false)) {
                    result.insert(property.name.clone(), json);
                }
            }
            Some(Value::Object(result))
        }
    }
}

/// Build the five-property CDP object preview without reading accessors.
pub fn build_preview(
    value: &ClientJsValue,
    kind: RuntimeRemoteObjectType,
    subtype: Option<RuntimeRemoteObjectSubtype>,
) -> RuntimeObjectPreview {
    let mut properties = Vec::new();
    let mut overflow = false;
    let source_properties: &[ClientJsProperty] = match value {
        ClientJsValue::Object(object) => &object.properties,
        ClientJsValue::Function(function) => &function.properties,
        _ => &[],
    };
    for property in source_properties {
        if properties.len() == MAX_PREVIEW_PROPERTIES {
            overflow = true;
            break;
        }
        match &property.kind {
            ClientJsPropertyKind::Accessor { .. } => properties.push(RuntimePropertyPreview {
                name: property.name.clone(),
                kind: RuntimePropertyPreviewType::Accessor,
                value: None,
                value_preview: None,
                subtype: None,
            }),
            ClientJsPropertyKind::Data { value, .. } => {
                let property_type = remote_type(value);
                let property_subtype = if property_type == RuntimeRemoteObjectType::Object {
                    subtype_of(value)
                } else {
                    None
                };
                properties.push(RuntimePropertyPreview {
                    name: property.name.clone(),
                    kind: preview_type(property_type),
                    value: Some(preview_text(value)),
                    value_preview: None,
                    subtype: property_subtype,
                });
            }
        }
    }
    RuntimeObjectPreview {
        kind,
        subtype,
        description: Some(describe(value)),
        overflow,
        properties,
    }
}

fn preview_type(kind: RuntimeRemoteObjectType) -> RuntimePropertyPreviewType {
    match kind {
        RuntimeRemoteObjectType::Object => RuntimePropertyPreviewType::Object,
        RuntimeRemoteObjectType::Function => RuntimePropertyPreviewType::Function,
        RuntimeRemoteObjectType::Undefined => RuntimePropertyPreviewType::Undefined,
        RuntimeRemoteObjectType::String => RuntimePropertyPreviewType::String,
        RuntimeRemoteObjectType::Number => RuntimePropertyPreviewType::Number,
        RuntimeRemoteObjectType::Boolean => RuntimePropertyPreviewType::Boolean,
        RuntimeRemoteObjectType::Symbol => RuntimePropertyPreviewType::Symbol,
        RuntimeRemoteObjectType::Bigint => RuntimePropertyPreviewType::Bigint,
    }
}

pub fn remote_type(value: &ClientJsValue) -> RuntimeRemoteObjectType {
    match value {
        ClientJsValue::Undefined => RuntimeRemoteObjectType::Undefined,
        ClientJsValue::Null | ClientJsValue::Object(_) => RuntimeRemoteObjectType::Object,
        ClientJsValue::Boolean(_) => RuntimeRemoteObjectType::Boolean,
        ClientJsValue::Number(_) => RuntimeRemoteObjectType::Number,
        ClientJsValue::String(_) => RuntimeRemoteObjectType::String,
        ClientJsValue::BigInt(_) => RuntimeRemoteObjectType::Bigint,
        ClientJsValue::Symbol { .. } => RuntimeRemoteObjectType::Symbol,
        ClientJsValue::Function(_) => RuntimeRemoteObjectType::Function,
    }
}

pub fn subtype_of(value: &ClientJsValue) -> Option<RuntimeRemoteObjectSubtype> {
    match value {
        ClientJsValue::Null => Some(RuntimeRemoteObjectSubtype::Null),
        ClientJsValue::Object(object) => object.subtype,
        _ => None,
    }
}

pub fn class_name(value: &ClientJsValue) -> String {
    match value {
        ClientJsValue::Function(function) => function_name(function),
        ClientJsValue::Symbol { .. } => "Symbol".to_owned(),
        ClientJsValue::Object(object) => object.class_name.clone(),
        _ => "Object".to_owned(),
    }
}

pub fn describe(value: &ClientJsValue) -> String {
    match value {
        ClientJsValue::Function(function) => {
            if function.source.is_empty() {
                function_name(function)
            } else {
                function.source.clone()
            }
        }
        ClientJsValue::Symbol { description } => match description {
            Some(description) => format!("Symbol({description})"),
            None => "Symbol()".to_owned(),
        },
        ClientJsValue::Object(object) => {
            if object.subtype == Some(RuntimeRemoteObjectSubtype::Array) {
                let length = object
                    .properties
                    .iter()
                    .find(|property| property.name == "length")
                    .and_then(|property| match &property.kind {
                        ClientJsPropertyKind::Data {
                            value: ClientJsValue::Number(number),
                            ..
                        } => Some(java_script_number(*number)),
                        _ => None,
                    })
                    .unwrap_or_else(|| "?".to_owned());
                return format!("Array({length})");
            }
            if object.subtype == Some(RuntimeRemoteObjectSubtype::Error) {
                let name = own_string(object, "name").unwrap_or_else(|| object.class_name.clone());
                let message = own_string(object, "message");
                return match message {
                    Some(message) if !message.is_empty() => format!("{name}: {message}"),
                    _ => name,
                };
            }
            object
                .description
                .clone()
                .unwrap_or_else(|| object.class_name.clone())
        }
        _ => class_name(value),
    }
}

pub fn preview_text(value: &ClientJsValue) -> String {
    let text = match value {
        ClientJsValue::String(text) => text.clone(),
        ClientJsValue::Number(number) => java_script_number(*number),
        ClientJsValue::Boolean(boolean) => boolean.to_string(),
        ClientJsValue::BigInt(integer) => integer.clone(),
        ClientJsValue::Symbol { description } => match description {
            Some(description) => format!("Symbol({description})"),
            None => "Symbol()".to_owned(),
        },
        ClientJsValue::Null => "null".to_owned(),
        ClientJsValue::Undefined => "undefined".to_owned(),
        _ => describe(value),
    };
    text.chars().take(100).collect()
}

pub fn function_name(function: &ClientJsFunction) -> String {
    if function.name.is_empty() {
        "Function".to_owned()
    } else {
        function.name.clone()
    }
}

fn own_string(object: &ClientJsObject, key: &str) -> Option<String> {
    object.properties.iter().find_map(|property| {
        if property.name != key {
            return None;
        }
        match &property.kind {
            ClientJsPropertyKind::Data {
                value: ClientJsValue::String(text),
                ..
            } => Some(text.clone()),
            _ => None,
        }
    })
}

fn semantic_reference(value: &ClientJsValue) -> Option<InspectorObjectReference> {
    match value {
        ClientJsValue::Object(object) => object.semantic_reference.clone(),
        ClientJsValue::Function(function) => function.semantic_reference.clone(),
        _ => None,
    }
}

fn java_script_number(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_991.0 {
        format!("{number:.0}")
    } else {
        number.to_string()
    }
}

/// JavaScript array-index test used by property filtering.
pub fn is_array_index(value: &str) -> bool {
    if value.is_empty()
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    value
        .parse::<u64>()
        .is_ok_and(|number| number < 4_294_967_295)
}

/// Prototype-chain walk over the immutable object mirror, bounded like the browser oracle.
pub fn prototype_chain(object: &Arc<ClientJsObject>) -> Vec<Arc<ClientJsObject>> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut current = object.prototype.clone();
    while let Some(prototype) = current {
        if result.len() >= MAX_CLASS_PROTOTYPE_DEPTH || !seen.insert(prototype.identity) {
            break;
        }
        current = prototype.prototype.clone();
        result.push(prototype);
    }
    result
}
