//! JSON materialization and total thrown-value rendering.
//!
//! A JavaScript realm can contain functions, symbols, sparse arrays, exotic
//! prototypes, getters, and cycles. `serde_json::Value` is already the native
//! Rust lossless-JSON representation, so those cases cannot be constructed at
//! this boundary; the recursive copier still enforces finite numbers and keeps
//! the exact path-oriented failure contract for integration adapters that
//! project realm values into JSON first.

use dsh_prelude::serde_json;
use serde_json::Value;
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Failure produced while copying a realm value as plain JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializeError {
    pub path: String,
    pub reason: String,
}

impl MaterializeError {
    pub fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reason: reason.into(),
        }
    }
}

impl Display for MaterializeError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.path, self.reason)
    }
}

impl Error for MaterializeError {}

fn display_json_as_javascript(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        // Array.prototype.toString joins element string coercions and renders
        // null/undefined entries as empty segments. Plain objects use their
        // ordinary Object.prototype string tag rather than JSON text.
        Value::Array(entries) => entries
            .iter()
            .map(|entry| match entry {
                Value::Null => String::new(),
                nested => display_json_as_javascript(nested),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// Render a thrown JSON-projected value to failure text without throwing:
/// prefer non-empty `stack`, then non-empty `message`, then JavaScript's
/// ordinary string coercion shape.
pub fn render_thrown_value(error: &Value) -> String {
    if let Some(object) = error.as_object() {
        if let Some(stack) = object.get("stack").and_then(Value::as_str) {
            if !stack.is_empty() {
                return stack.to_owned();
            }
        }
        if let Some(message) = object.get("message").and_then(Value::as_str) {
            if !message.is_empty() {
                return message.to_owned();
            }
        }
    }
    display_json_as_javascript(error)
}

/// Render any Rust error through the same total-error channel.
pub fn render_thrown(error: &(dyn Error + 'static)) -> String {
    let text = error.to_string();
    if text.is_empty() {
        "[unrenderable thrown value]".to_owned()
    } else {
        text
    }
}

/// Copy one already-projected JSON value while checking every numeric leaf.
pub fn materialize_json(value: &Value, root: &str) -> Result<Value, MaterializeError> {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(value.clone()),
        Value::Number(number) => {
            if let Some(float) = number.as_f64() {
                if !float.is_finite() {
                    return Err(MaterializeError::new(
                        root,
                        "non-finite numbers are not JSON data",
                    ));
                }
            }
            Ok(value.clone())
        }
        Value::Array(entries) => {
            let mut out = Vec::with_capacity(entries.len());
            for (index, entry) in entries.iter().enumerate() {
                out.push(materialize_json(entry, &format!("{root}[{index}]"))?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(entries) => {
            let mut out = serde_json::Map::with_capacity(entries.len());
            for (key, entry) in entries {
                out.insert(
                    key.clone(),
                    materialize_json(entry, &format!("{root}.{key}"))?,
                );
            }
            Ok(Value::Object(out))
        }
    }
}

/// Copy a realm result. `None` represents JavaScript `undefined`, which is
/// accepted only at the root as a valueless script return.
pub fn materialize_from_realm(
    value: Option<&Value>,
    root: &str,
) -> Result<Option<Value>, MaterializeError> {
    match value {
        None => Ok(None),
        Some(value) => materialize_json(value, root).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::serde_json::json;
    use super::{materialize_from_realm, materialize_json, render_thrown_value};

    #[test]
    fn copies_nested_plain_json() {
        let input =
            json!({"a": 1, "b": "x", "c": true, "d": null, "list": [1, [2, {"deep": "y"}]]});
        let output = materialize_json(&input, "value").expect("plain JSON copies");
        assert_eq!(output, input);
    }

    #[test]
    fn accepts_undefined_only_at_root() {
        assert_eq!(
            materialize_from_realm(None, "value").expect("root undefined"),
            None
        );
        let value = json!({"x": 1});
        assert_eq!(
            materialize_from_realm(Some(&value), "value").expect("root value"),
            Some(json!({"x": 1}))
        );
    }

    #[test]
    fn prefers_stack_then_message() {
        assert_eq!(
            render_thrown_value(&json!({"stack": "stack text", "message": "message text"})),
            "stack text"
        );
        assert_eq!(
            render_thrown_value(&json!({"message": "message text"})),
            "message text"
        );
        assert_eq!(render_thrown_value(&json!("plain")), "plain");
        assert_eq!(render_thrown_value(&json!(null)), "null");
        assert_eq!(render_thrown_value(&json!([1, null, ["x"]])), "1,,x");
        assert_eq!(
            render_thrown_value(&json!({"other": true})),
            "[object Object]"
        );
    }
}
