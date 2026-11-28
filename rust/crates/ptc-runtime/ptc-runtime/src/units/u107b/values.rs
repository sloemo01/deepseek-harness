//! Host-authored structured values carried through PTC bindings.
//!
//! TypeScript uses structural typing here: `PtcImage` and
//! `PtcInspectableValue` are class instances while also satisfying the JSON
//! object type. Rust cannot represent that object identity inside
//! `serde_json::Value`, so binding resolutions use an extended JSON tree with
//! an explicit image leaf while [`PtcJsonValue`](super::types::PtcJsonValue)
//! remains pure lossless JSON.

use serde_json::{Map, Number, Value};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use super::types::{ImageAttachmentRef, JavaScriptObjectMap, PtcJsonValue};

/// A stored image readable from the program's execution environment.
///
/// Instances are immutable after construction, matching the frozen TypeScript
/// class instance.
#[derive(Clone, PartialEq)]
pub struct PtcImage {
    path: String,
    attachment: ImageAttachmentRef,
}

impl PtcImage {
    /// Describe one immutable image file in the execution world.
    pub fn new(path: impl Into<String>, attachment: ImageAttachmentRef) -> Self {
        Self {
            path: path.into(),
            attachment,
        }
    }

    /// Absolute attachment file path readable in the execution world.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Stored image selected when the program inspects this value.
    pub fn attachment(&self) -> &ImageAttachmentRef {
        &self.attachment
    }

    pub fn into_parts(self) -> (String, ImageAttachmentRef) {
        (self.path, self.attachment)
    }
}

impl fmt::Debug for PtcImage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PtcImage")
            .field("path", &self.path)
            .field("attachment", &self.attachment)
            .finish()
    }
}

/// Extended JSON data that can cross a host binding resolution.
///
/// Every variant except [`PtcBindingValue::Image`] is lossless JSON. Image
/// leaves are host-only identity markers; providers either bridge them with
/// their image protocol or reject the value rather than corrupting it.
#[derive(Clone, Debug, PartialEq)]
pub enum PtcBindingValue {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<PtcBindingValue>),
    Object(JavaScriptObjectMap<PtcBindingValue>),
    Image(PtcImage),
}

impl PtcBindingValue {
    /// Return the pure JSON representation when no host image identity appears.
    pub fn to_json_value(&self) -> Option<PtcJsonValue> {
        match self {
            Self::Null => Some(Value::Null),
            Self::Bool(value) => Some(Value::Bool(*value)),
            Self::Number(value) => Some(Value::Number(value.clone())),
            Self::String(value) => Some(Value::String(value.clone())),
            Self::Array(values) => values
                .iter()
                .map(Self::to_json_value)
                .collect::<Option<Vec<_>>>()
                .map(Value::Array),
            Self::Object(values) => {
                let mut object = Map::new();
                for (key, value) in values {
                    object.insert(key.clone(), value.to_json_value()?);
                }
                Some(Value::Object(object))
            }
            Self::Image(_) => None,
        }
    }

    pub fn is_lossless_json(&self) -> bool {
        self.to_json_value().is_some()
    }
}

impl From<Value> for PtcBindingValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(value),
            Value::Number(value) => Self::Number(value),
            Value::String(value) => Self::String(value),
            Value::Array(values) => Self::Array(values.into_iter().map(Self::from).collect()),
            Value::Object(values) => Self::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, Self::from(value)))
                    .collect(),
            ),
        }
    }
}

impl From<PtcImage> for PtcBindingValue {
    fn from(image: PtcImage) -> Self {
        Self::Image(image)
    }
}

impl From<JavaScriptObjectMap<PtcBindingValue>> for PtcBindingValue {
    fn from(values: JavaScriptObjectMap<PtcBindingValue>) -> Self {
        Self::Object(values)
    }
}

impl From<Vec<PtcBindingValue>> for PtcBindingValue {
    fn from(values: Vec<PtcBindingValue>) -> Self {
        Self::Array(values)
    }
}

/// The object or array payload of a [`PtcInspectableValue`].
#[derive(Clone, Debug, PartialEq)]
pub enum PtcInspectableData {
    Array(Vec<PtcBindingValue>),
    Object(JavaScriptObjectMap<PtcBindingValue>),
}

impl PtcInspectableData {
    pub fn as_binding_value(&self) -> PtcBindingValue {
        match self {
            Self::Array(values) => PtcBindingValue::Array(values.clone()),
            Self::Object(values) => PtcBindingValue::Object(values.clone()),
        }
    }

    pub fn to_json_value(&self) -> Option<PtcJsonValue> {
        self.as_binding_value().to_json_value()
    }
}

/// A binding result whose unchanged object or array displays supplied text
/// when inspected directly.
#[derive(Clone, Debug, PartialEq)]
pub struct PtcInspectableValue {
    value: PtcInspectableData,
    text: String,
}

impl PtcInspectableValue {
    /// Associate an object or array with its host-authored inspection text.
    pub fn new(value: PtcInspectableData, text: impl Into<String>) -> Self {
        Self {
            value,
            text: text.into(),
        }
    }

    pub fn object(values: JavaScriptObjectMap<PtcBindingValue>, text: impl Into<String>) -> Self {
        Self::new(PtcInspectableData::Object(values), text)
    }

    pub fn array(values: Vec<PtcBindingValue>, text: impl Into<String>) -> Self {
        Self::new(PtcInspectableData::Array(values), text)
    }

    /// The JSON object or array delivered unchanged to the program.
    pub fn value(&self) -> &PtcInspectableData {
        &self.value
    }

    /// Text shown by a direct inspection of the unchanged value; empty text emits nothing.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn into_parts(self) -> (PtcInspectableData, String) {
        (self.value, self.text)
    }
}

/// One top-level host binding resolution.
///
/// Only the top-level inspectable wrapper is unwrapped by a provider, exactly
/// like `instanceof PtcInspectableValue` in the TypeScript runtime.
#[derive(Clone, Debug, PartialEq)]
pub enum PtcBindingOutcome {
    Value(PtcBindingValue),
    Inspectable(PtcInspectableValue),
}

impl PtcBindingOutcome {
    /// Inspection text carried by a top-level inspectable resolution.
    pub fn inspection_text(&self) -> Option<&str> {
        match self {
            Self::Value(_) => None,
            Self::Inspectable(value) => Some(value.text()),
        }
    }

    /// Data delivered to the program after removing a top-level inspectable wrapper.
    pub fn program_value(&self) -> PtcBindingValue {
        match self {
            Self::Value(value) => value.clone(),
            Self::Inspectable(value) => value.value().as_binding_value(),
        }
    }
}

impl From<Value> for PtcBindingOutcome {
    fn from(value: Value) -> Self {
        Self::Value(PtcBindingValue::from(value))
    }
}

impl From<PtcBindingValue> for PtcBindingOutcome {
    fn from(value: PtcBindingValue) -> Self {
        Self::Value(value)
    }
}

impl From<PtcImage> for PtcBindingOutcome {
    fn from(image: PtcImage) -> Self {
        Self::Value(PtcBindingValue::Image(image))
    }
}

impl From<PtcInspectableValue> for PtcBindingOutcome {
    fn from(value: PtcInspectableValue) -> Self {
        Self::Inspectable(value)
    }
}

/// Display text for a rejected host binding call.
///
/// The TypeScript seam transports an untyped promise rejection. Native Rust
/// callers supply the exact text that JavaScript `String(error)` would have
/// produced; the runtime injects it into the namespace rejection class.
pub type PtcBindingRejection = String;

/// Result of one host binding invocation.
pub type PtcBindingResult = Result<PtcBindingOutcome, PtcBindingRejection>;

type BindingFuture = Pin<Box<dyn Future<Output = PtcBindingResult> + Send + 'static>>;
type BindingCallable = dyn Fn(PtcJsonValue) -> BindingFuture + Send + Sync;

/// One host-side async callable exposed to a program.
#[derive(Clone)]
pub struct PtcBindingFunction {
    callable: Arc<BindingCallable>,
}

impl PtcBindingFunction {
    pub fn new<F, Fut>(callable: F) -> Self
    where
        F: Fn(PtcJsonValue) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PtcBindingResult> + Send + 'static,
    {
        Self {
            callable: Arc::new(move |args| Box::pin(callable(args))),
        }
    }

    pub fn invoke(&self, args: PtcJsonValue) -> BindingFuture {
        (self.callable)(args)
    }

    pub async fn call(&self, args: PtcJsonValue) -> PtcBindingResult {
        self.invoke(args).await
    }
}

impl fmt::Debug for PtcBindingFunction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PtcBindingFunction(<host callable>)")
    }
}
