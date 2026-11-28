//! Small value helpers shared by the engine and host.
//!
//! This is the native port of `values.ts`. Rust's `serde_json::Value` is
//! already a JSON-representable value, so the JavaScript-only `undefined`,
//! function, and symbol cases are outside this typed boundary.

use std::collections::HashMap;
use std::fmt::Display;

use dsh_prelude::serde_json::{self, Value};

/// The message of a thrown value: an error's `message`, anything else as text.
///
/// Rust errors already carry only their message in `Display`; this function is
/// the typed counterpart of `error instanceof Error ? error.message : String(error)`.
pub fn message_of(error: &dyn Display) -> String {
    error.to_string()
}

/// Best-effort text for an untyped JSON boundary value, matching JavaScript's
/// `String(value)` for the JSON scalar shapes and arrays/objects closely
/// enough for diagnostics.
pub fn message_of_value(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => {
            if let Some(integer) = value.as_i64() {
                integer.to_string()
            } else if let Some(unsigned) = value.as_u64() {
                unsigned.to_string()
            } else {
                let number = value.as_f64().unwrap_or_default();
                if number == 0.0 {
                    "0".into()
                } else if number.fract() == 0.0 && number.abs() < 1e21 {
                    format!("{number:.0}")
                } else {
                    number.to_string()
                }
            }
        }
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                scalar => message_of_value(scalar),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// A mod's call input as a field record; anything that is not an object reads as empty.
pub fn record(input: &Value) -> HashMap<String, Value> {
    input
        .as_object()
        .map(|object| {
            object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// Error type corresponding to JavaScript's `TypeError` at this boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueTypeError {
    message: String,
}

impl ValueTypeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for ValueTypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ValueTypeError {}

/// Require one string field of a mod's call input.
///
/// # Errors
///
/// Returns the exact TypeScript message `<what> must be a string` when the
/// value is not a string.
pub fn require_string(value: Option<&Value>, what: &str) -> Result<String, ValueTypeError> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| ValueTypeError::new(format!("{what} must be a string")))
}

/// `JSON.stringify` as typed by what it does.
///
/// A `serde_json::Value` is always JSON-encodable, so this returns `None` only
/// in the impossible event of a serializer failure. The JavaScript values for
/// which `JSON.stringify` returns `undefined` cannot inhabit this typed input.
pub fn stringify(value: &Value) -> Option<String> {
    serde_json::to_string(value).ok()
}

/// The lossless JSON copy of a value crossing the mods boundary.
pub fn json_value_of(value: &Value) -> Option<Value> {
    stringify(value).and_then(|encoded| serde_json::from_str(&encoded).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn record_reads_only_objects() {
        assert!(record(&json!(null)).is_empty());
        assert!(record(&json!("x")).is_empty());
        assert_eq!(record(&json!({"a":1}))["a"], json!(1));
    }

    #[test]
    fn require_string_has_exact_message() {
        assert_eq!(require_string(Some(&json!("x")), "path").unwrap(), "x");
        assert_eq!(
            require_string(Some(&json!(1)), "path")
                .unwrap_err()
                .message(),
            "path must be a string"
        );
    }

    #[test]
    fn stringify_preserves_json_scalars() {
        assert_eq!(stringify(&json!(null)).as_deref(), Some("null"));
        assert_eq!(
            stringify(&json!({"x":[1,true]})).as_deref(),
            Some("{\"x\":[1,true]}")
        );
    }

    #[test]
    fn message_of_value_uses_javascript_text_conversion() {
        assert_eq!(message_of_value(&serde_json::json!(1.0)), "1");
        assert_eq!(message_of_value(&serde_json::json!(-0.0)), "0");
        assert_eq!(
            message_of_value(&serde_json::json!([null, 1.0, {"a": 1}, [2]])),
            ",1,[object Object],2"
        );
    }
}
