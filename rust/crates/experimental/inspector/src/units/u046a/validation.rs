//! Exact-object and scalar validation shared by the versioned Inspector wire protocols.

use dsh_prelude::serde_json::{Map, Value};

/// Protocol validation result. The message intentionally matches the TypeScript diagnostics.
pub type ProtocolResult<T> = Result<T, String>;

/// Require a JSON object containing only fields from `keys`.
pub fn exact_object<'a>(
    value: &'a Value,
    keys: &[&str],
    label: &str,
) -> ProtocolResult<&'a Map<String, Value>> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("inspector protocol: {label} must be an object"))?;
    exact_keys(object, keys, label)?;
    Ok(object)
}

/// Reject fields outside one versioned object's declared field set.
pub fn exact_keys(object: &Map<String, Value>, keys: &[&str], label: &str) -> ProtocolResult<()> {
    for key in object.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(format!(
                "inspector protocol: {label} has unknown field {}",
                Value::String(key.clone())
            ));
        }
    }
    Ok(())
}

/// Read a required string field.
pub fn string_field<'a>(object: &'a Map<String, Value>, key: &str) -> ProtocolResult<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {key} must be a string"))
}

/// Read an optional string field.
pub fn optional_string_field<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> ProtocolResult<Option<&'a str>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(Some)
            .ok_or_else(|| format!("inspector protocol: {key} must be a string")),
    }
}

/// Read a required boolean field.
pub fn boolean_field(object: &Map<String, Value>, key: &str) -> ProtocolResult<bool> {
    object
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("inspector protocol: {key} must be boolean"))
}

/// Read a required finite number field.
pub fn finite_number_field(object: &Map<String, Value>, key: &str) -> ProtocolResult<f64> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("inspector protocol: {key} must be finite"))
}

/// Read a required non-negative safe integer.
pub fn natural_field(object: &Map<String, Value>, key: &str) -> ProtocolResult<u64> {
    natural_value(object.get(key), key)
}

/// Validate one non-negative safe integer in the ECMAScript safe-integer range.
pub fn natural_value(value: Option<&Value>, label: &str) -> ProtocolResult<u64> {
    let number = value
        .and_then(Value::as_u64)
        .filter(|value| *value <= 9_007_199_254_740_991)
        .ok_or_else(|| {
            format!("inspector protocol: {label} must be a non-negative safe integer")
        })?;
    Ok(number)
}

/// Validate one positive safe integer in the ECMAScript safe-integer range.
pub fn positive_natural(value: u64, label: &str) -> ProtocolResult<u64> {
    if value == 0 || value > 9_007_199_254_740_991 {
        return Err(format!(
            "inspector protocol: {label} must be a positive safe integer"
        ));
    }
    Ok(value)
}

/// Validate one optional non-negative finite number.
pub fn optional_non_negative_number(
    object: &Map<String, Value>,
    key: &str,
) -> ProtocolResult<Option<f64>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|number| number.is_finite() && *number >= 0.0)
            .map(Some)
            .ok_or_else(|| {
                format!("inspector protocol: {key} must be a non-negative finite number")
            }),
    }
}

/// Validate a topic string accepted by source/open.
pub fn validate_topic(value: &str) -> ProtocolResult<()> {
    if value.is_empty() || value.len() > 128 {
        return Err(format!(
            "inspector protocol: every source topic must contain 1 to 128 characters"
        ));
    }
    Ok(())
}
