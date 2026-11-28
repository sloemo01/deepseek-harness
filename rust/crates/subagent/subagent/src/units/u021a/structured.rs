//! Structured-output extraction and shallow JSON-schema validation.

use super::types::StructuredOutputResult;
use serde_json::Value;

fn type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

/// Validate the model-owned subset used in tool contracts: type, required,
/// properties, items, enum, and const. Unknown extension keywords remain ignored,
/// preserving JSON Schema forward compatibility.
pub fn validate_json_schema(schema: &Value, value: &Value, path: &str, errors: &mut Vec<String>) {
    if let Some(expected) = schema.get("type").and_then(Value::as_str) {
        if !type_matches(expected, value) {
            errors.push(format!("{path}: expected {expected}"));
            return;
        }
    }
    if let Some(one) = schema.get("const") {
        if one != value {
            errors.push(format!("{path}: must equal const"))
        }
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        if !values.contains(value) {
            errors.push(format!("{path}: must be one of enum values"))
        }
    }
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for key in required.iter().filter_map(Value::as_str) {
            if value.get(key).is_none() {
                errors.push(format!("{path}.{key}: required property is missing"))
            }
        }
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (key, child) in properties {
            if let Some(child_value) = value.get(key) {
                validate_json_schema(child, child_value, &format!("{path}.{key}"), errors)
            }
        }
    }
    if let Some(items) = schema.get("items") {
        if let Some(array) = value.as_array() {
            for (index, child) in array.iter().enumerate() {
                validate_json_schema(items, child, &format!("{path}[{index}]"), errors)
            }
        }
    }
}

pub fn validate_structured_output(schema: Option<&Value>, value: Value) -> StructuredOutputResult {
    let mut errors = Vec::new();
    if let Some(schema) = schema {
        validate_json_schema(schema, &value, "$", &mut errors)
    }
    StructuredOutputResult {
        valid: errors.is_empty(),
        value: errors.is_empty().then_some(value),
        errors,
    }
}

/// Extract the first JSON object/array from final assistant text. Leading prose
/// is rejected unless the complete trimmed text is JSON; this avoids silently
/// accepting partial structured output.
pub fn extract_structured_output(text: &str) -> Option<Value> {
    serde_json::from_str(text.trim()).ok()
}
