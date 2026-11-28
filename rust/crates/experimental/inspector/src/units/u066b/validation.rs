//! Shared exact-object readers for versioned Inspector wire protocols.
//!
//! Port of `shared/validation.ts` over `serde_json::Value`.

use serde_json::Value;

use crate::units::u066b::identity::{InspectorProtocolError, InspectorResult, inspector_id};

/// Whether a value is a non-array object record (`isPlainObject` restricted to
/// JSON wire values, where every object is a plain object).
pub fn is_plain_object(value: &Value) -> bool {
    value.is_object()
}

/// Require a plain object containing only the listed fields (`exactObject`).
pub fn exact_object<'a>(
    value: &'a Value,
    keys: &[&str],
    label: &str,
) -> InspectorResult<&'a serde_json::Map<String, Value>> {
    let Some(record) = value.as_object() else {
        return Err(InspectorProtocolError(format!(
            "inspector protocol: {label} must be an object"
        )));
    };
    exact_keys(record, keys, label)?;
    Ok(record)
}

/// Reject fields outside one versioned object's declared field set
/// (`exactKeys`).
pub fn exact_keys(
    value: &serde_json::Map<String, Value>,
    keys: &[&str],
    label: &str,
) -> InspectorResult<()> {
    for key in value.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(InspectorProtocolError(format!(
                "inspector protocol: {label} has unknown field {}",
                serde_json::to_string(key).unwrap_or_else(|_| key.clone())
            )));
        }
    }
    Ok(())
}

/// Read one non-empty opaque identifier (`wireId`).
pub fn wire_id(value: &Value, label: &str) -> InspectorResult<String> {
    let Some(text) = value.as_str() else {
        return Err(InspectorProtocolError(format!(
            "inspector protocol: {label} must be a string"
        )));
    };
    inspector_id(text, label)
}

/// Read one optional string field (`optionalString`).
pub fn optional_string(
    value: &serde_json::Map<String, Value>,
    key: &str,
) -> InspectorResult<Option<String>> {
    let Some(item) = value.get(key) else {
        return Ok(None);
    };
    if item.is_null() {
        // `undefined` fields never serialize to JSON; null is not a string.
        return Err(InspectorProtocolError(format!(
            "inspector protocol: {key} must be a string"
        )));
    }
    match item.as_str() {
        Some(text) => Ok(Some(text.to_owned())),
        None => Err(InspectorProtocolError(format!(
            "inspector protocol: {key} must be a string"
        ))),
    }
}

/// Read one optional boolean field (`optionalBoolean`).
pub fn optional_boolean(
    value: &serde_json::Map<String, Value>,
    key: &str,
) -> InspectorResult<Option<bool>> {
    let Some(item) = value.get(key) else {
        return Ok(None);
    };
    item.as_bool().map(Some).ok_or_else(|| {
        InspectorProtocolError(format!("inspector protocol: {key} must be a boolean"))
    })
}

/// Read one optional non-negative finite number field
/// (`optionalNonNegativeNumber`).
pub fn optional_non_negative_number(
    value: &serde_json::Map<String, Value>,
    key: &str,
) -> InspectorResult<Option<f64>> {
    let Some(item) = value.get(key) else {
        return Ok(None);
    };
    match item.as_f64() {
        Some(number) if number.is_finite() && number >= 0.0 => Ok(Some(number)),
        _ => Err(InspectorProtocolError(format!(
            "inspector protocol: {key} must be a non-negative finite number"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn exact_object_rejects_unknown_keys() {
        let value = json!({ "a": 1, "b": 2 });
        assert!(exact_object(&value, &["a", "b"], "thing").is_ok());
        let extra = json!({ "a": 1, "c": 2 });
        let error = exact_object(&extra, &["a", "b"], "thing").unwrap_err();
        assert_eq!(error.0, "inspector protocol: thing has unknown field \"c\"");
        assert!(exact_object(&json!([]), &["a"], "thing").is_err());
    }

    #[test]
    fn wire_id_reads_non_empty_strings() {
        assert_eq!(wire_id(&json!("abc"), "id").unwrap(), "abc");
        assert!(wire_id(&json!(3), "id").is_err());
        assert!(wire_id(&json!(""), "id").is_err());
    }

    #[test]
    fn optional_readers() {
        let record = json!({ "name": "x", "flag": true, "count": 2.0 })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(optional_string(&record, "name").unwrap(), Some("x".into()));
        assert_eq!(optional_string(&record, "missing").unwrap(), None);
        assert_eq!(optional_boolean(&record, "flag").unwrap(), Some(true));
        assert_eq!(
            optional_non_negative_number(&record, "count").unwrap(),
            Some(2.0)
        );
        let bad = json!({ "count": -1 }).as_object().unwrap().clone();
        assert!(optional_non_negative_number(&bad, "count").is_err());
    }
}
