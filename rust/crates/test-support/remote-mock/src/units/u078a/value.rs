//! Dynamic JavaScript-shaped values, errors, and cancellation tokens used by the mock.

use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::{self, Map, Number, Value};
use dsh_prelude::tokio::sync::watch;

/// A dynamically typed value in the TypeScript mock's object graph.
///
/// Rust cannot accept literally `unknown` at a static boundary, so this enum
/// preserves the distinctions that matter to the mock: explicit `undefined`,
/// lossless JSON data, errors, abort signals, and opaque host objects.
#[derive(Clone)]
pub enum DynamicValue {
    Undefined,
    Null,
    Bool(bool),
    Number(Number),
    /// A JavaScript numeric value outside lossless JSON (NaN or either infinity).
    InvalidNumber(f64),
    String(String),
    Array(Vec<DynamicValue>),
    Object(BTreeMap<String, DynamicValue>),
    Error(Arc<MockError>),
    Signal(AbortSignal),
    Opaque(Arc<dyn Any + Send + Sync>),
}

impl DynamicValue {
    pub fn object(entries: impl IntoIterator<Item = (impl Into<String>, DynamicValue)>) -> Self {
        Self::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    pub fn array(items: impl IntoIterator<Item = DynamicValue>) -> Self {
        Self::Array(items.into_iter().collect())
    }

    pub fn string(value: impl Into<String>) -> Self {
        Self::String(value.into())
    }

    pub fn number(value: f64) -> Self {
        Number::from_f64(value).map_or(Self::InvalidNumber(value), Self::Number)
    }

    /// Convert ordinary serde JSON into the dynamic representation.
    pub fn from_json(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(value),
            Value::Number(value) => Self::Number(value),
            Value::String(value) => Self::String(value),
            Value::Array(values) => Self::Array(values.into_iter().map(Self::from_json).collect()),
            Value::Object(values) => Self::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, Self::from_json(value)))
                    .collect(),
            ),
        }
    }

    /// Convert to serde JSON using JavaScript's undefined projection: array
    /// holes become null and object properties whose value is undefined are omitted.
    pub fn to_json(&self) -> Option<Value> {
        match self {
            Self::Undefined => None,
            Self::Null => Some(Value::Null),
            Self::Bool(value) => Some(Value::Bool(*value)),
            Self::Number(value) => Some(Value::Number(value.clone())),
            Self::String(value) => Some(Value::String(value.clone())),
            Self::Array(values) => Some(Value::Array(
                values
                    .iter()
                    .map(|value| value.to_json().unwrap_or(Value::Null))
                    .collect(),
            )),
            Self::Object(values) => Some(Value::Object(
                values
                    .iter()
                    .filter_map(|(key, value)| value.to_json().map(|value| (key.clone(), value)))
                    .collect::<Map<_, _>>(),
            )),
            Self::Error(_) | Self::Signal(_) | Self::Opaque(_) | Self::InvalidNumber(_) => None,
        }
    }

    /// JavaScript-like `String(value)` conversion used in thrown-value errors.
    pub fn display_string(&self) -> String {
        match self {
            Self::Undefined => "undefined".to_string(),
            Self::Null => "null".to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Number(value) => value.to_string(),
            Self::InvalidNumber(value) if value.is_nan() => "NaN".to_string(),
            Self::InvalidNumber(value) if value.is_sign_positive() => "Infinity".to_string(),
            Self::InvalidNumber(_) => "-Infinity".to_string(),
            Self::String(value) => value.clone(),
            Self::Array(values) => values
                .iter()
                .map(|value| match value {
                    Self::Undefined | Self::Null => String::new(),
                    _ => value.display_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
            Self::Object(_) => "[object Object]".to_string(),
            Self::Error(error) => error.message.clone(),
            Self::Signal(_) | Self::Opaque(_) => "[object Object]".to_string(),
        }
    }
}

impl fmt::Debug for DynamicValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undefined => formatter.write_str("undefined"),
            Self::Null => formatter.write_str("null"),
            Self::Bool(value) => fmt::Debug::fmt(value, formatter),
            Self::Number(value) => fmt::Debug::fmt(value, formatter),
            Self::InvalidNumber(value) => fmt::Debug::fmt(value, formatter),
            Self::String(value) => fmt::Debug::fmt(value, formatter),
            Self::Array(value) => fmt::Debug::fmt(value, formatter),
            Self::Object(value) => fmt::Debug::fmt(value, formatter),
            Self::Error(value) => formatter
                .debug_tuple("Error")
                .field(&value.message)
                .finish(),
            Self::Signal(_) => formatter.write_str("AbortSignal"),
            Self::Opaque(_) => formatter.write_str("Opaque"),
        }
    }
}

impl PartialEq for DynamicValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Number(left), Self::Number(right)) => left == right,
            (Self::InvalidNumber(left), Self::InvalidNumber(right)) => {
                left.to_bits() == right.to_bits()
            }
            (Self::String(left), Self::String(right)) => left == right,
            (Self::Array(left), Self::Array(right)) => left == right,
            (Self::Object(left), Self::Object(right)) => left == right,
            (Self::Error(left), Self::Error(right)) => left.message == right.message,
            (Self::Signal(left), Self::Signal(right)) => left.same_as(right),
            (Self::Opaque(left), Self::Opaque(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }
}

impl Eq for DynamicValue {}

impl From<Value> for DynamicValue {
    fn from(value: Value) -> Self {
        Self::from_json(value)
    }
}

impl From<&Value> for DynamicValue {
    fn from(value: &Value) -> Self {
        Self::from_json(value.clone())
    }
}

impl From<()> for DynamicValue {
    fn from(_: ()) -> Self {
        Self::Undefined
    }
}

impl From<bool> for DynamicValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for DynamicValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

impl From<String> for DynamicValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<serde_json::Number> for DynamicValue {
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}

macro_rules! number_value {
    ($($ty:ty),* $(,)?) => {
        $(impl From<$ty> for DynamicValue {
            fn from(value: $ty) -> Self { Self::Number(Number::from(value)) }
        })*
    };
}
number_value!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

impl From<f32> for DynamicValue {
    fn from(value: f32) -> Self {
        Self::number(f64::from(value))
    }
}

impl From<f64> for DynamicValue {
    fn from(value: f64) -> Self {
        Self::number(value)
    }
}

impl<T: Into<DynamicValue>> From<Vec<T>> for DynamicValue {
    fn from(values: Vec<T>) -> Self {
        Self::Array(values.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<DynamicValue>> From<Option<T>> for DynamicValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Undefined, Into::into)
    }
}

/// Structured stand-in for JavaScript `Error` values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockError {
    pub message: String,
    pub reason: Option<Box<DynamicValue>>,
    pub(crate) missing_unary_rule: bool,
}

impl MockError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            reason: None,
            missing_unary_rule: false,
        }
    }

    pub fn with_reason(message: impl Into<String>, reason: DynamicValue) -> Self {
        Self {
            message: message.into(),
            reason: Some(Box::new(reason)),
            missing_unary_rule: false,
        }
    }
}

impl fmt::Display for MockError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl MockError {
    pub(crate) fn missing_unary_rule(message: impl Into<String>) -> Self {
        let mut error = Self::new(message);
        error.missing_unary_rule = true;
        error
    }

    pub(crate) fn is_missing_unary_rule(&self) -> bool {
        self.missing_unary_rule
    }
}

impl std::error::Error for MockError {}

impl From<&str> for MockError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

impl From<String> for MockError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<MockError> for DynamicValue {
    fn from(error: MockError) -> Self {
        Self::Error(std::sync::Arc::new(error))
    }
}

impl From<AbortSignal> for DynamicValue {
    fn from(signal: AbortSignal) -> Self {
        Self::Signal(signal)
    }
}

/// The `Error` a thrown dynamic value stands for: itself, or an Error carrying its string form.
pub fn to_error(reason: DynamicValue) -> MockError {
    match reason {
        DynamicValue::Error(error) => (*error).clone(),
        value => MockError::new(value.display_string()),
    }
}

/// Validate strict lossless JSON. Top-level `undefined` is an allowed uplink item,
/// but nested undefined and non-data host values are not.
pub fn is_remote_json_value(value: &DynamicValue) -> bool {
    match value {
        DynamicValue::Undefined
        | DynamicValue::Error(_)
        | DynamicValue::Signal(_)
        | DynamicValue::Opaque(_)
        | DynamicValue::InvalidNumber(_) => false,
        DynamicValue::Number(number) => number.as_f64().is_none_or(|number| {
            number.is_finite() && !(number == 0.0 && number.is_sign_negative())
        }),
        DynamicValue::Array(items) => items.iter().all(is_remote_json_value),
        DynamicValue::Object(object) => object.values().all(is_remote_json_value),
        DynamicValue::Null | DynamicValue::Bool(_) | DynamicValue::String(_) => true,
    }
}

/// Whether one uplink item is acceptable. Unlike nested data, the item itself may be undefined.
pub fn is_remote_uplink_item(value: &DynamicValue) -> bool {
    matches!(value, DynamicValue::Undefined) || is_remote_json_value(value)
}

#[derive(Debug)]
struct AbortShared {
    sender: watch::Sender<bool>,
    reason: Mutex<Option<DynamicValue>>,
    aborted: AtomicBool,
}

/// Owner side of the mock's AbortSignal equivalent.
#[derive(Clone)]
pub struct AbortController {
    shared: Arc<AbortShared>,
}

impl AbortController {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(false);
        Self {
            shared: Arc::new(AbortShared {
                sender,
                reason: Mutex::new(None),
                aborted: AtomicBool::new(false),
            }),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            shared: self.shared.clone(),
            receiver: self.shared.sender.subscribe(),
        }
    }

    pub fn abort(&self, reason: impl Into<DynamicValue>) {
        if self.shared.aborted.swap(true, Ordering::SeqCst) {
            return;
        }
        *self
            .shared
            .reason
            .lock()
            .expect("abort reason mutex poisoned") = Some(reason.into());
        self.shared.sender.send_replace(true);
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

/// Clonable cancellation/abort face passed to calls and streams.
#[derive(Clone)]
pub struct AbortSignal {
    shared: Arc<AbortShared>,
    receiver: watch::Receiver<bool>,
}

impl AbortSignal {
    pub fn idle() -> Self {
        AbortController::new().signal()
    }

    pub fn aborted(&self) -> bool {
        self.shared.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> DynamicValue {
        self.shared
            .reason
            .lock()
            .expect("abort reason mutex poisoned")
            .clone()
            .unwrap_or(DynamicValue::Undefined)
    }

    pub async fn cancelled(&mut self) {
        if *self.receiver.borrow() {
            return;
        }
        while self.receiver.changed().await.is_ok() {
            if *self.receiver.borrow() {
                return;
            }
        }
    }

    pub fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

impl fmt::Debug for AbortSignal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AbortSignal")
            .field("aborted", &self.aborted())
            .finish()
    }
}

/// The Client success envelope `{ ok: true, value }`.
pub fn ok(value: impl Into<DynamicValue>) -> DynamicValue {
    DynamicValue::object([("ok", DynamicValue::Bool(true)), ("value", value.into())])
}
