//! JSON Schema subset validation for literal defaults.
//!
//! The oracle validates literal defaults with Ajv in non-strict mode against
//! the projected core schema. The projected cores use a bounded keyword set —
//! `type`, `const`, `properties`, `required`, `additionalProperties`,
//! `patternProperties`, `propertyNames`, `items`, `prefixItems`, `minItems`,
//! `maxItems`, `anyOf`, `not`, `minimum`, `maximum`, `multipleOf`,
//! `minLength`, `maxLength`, and `pattern` — so a native subset validator
//! covers the exact validation surface. `$ref` never appears in a validated
//! core because recursive schemas resolve omission to `'unknown'` before
//! validation. Regex `pattern` uses Rust `regex` syntax; the portability
//! checker has already restricted emitted patterns to the portable subset
//! where the syntaxes agree on ASCII inputs, and default validation inputs
//! are literals rather than hostile strings.

use serde_json::Value;

/// Validate `value` against the projected core schema subset. Unknown keywords
/// are annotations here and pass, matching the oracle's non-strict Ajv setup.
pub fn validate(schema: &Value, value: &Value) -> bool {
    match schema {
        Value::Bool(true) => true,
        Value::Bool(false) => false,
        Value::Object(object) => validate_object(object, value),
        _ => true,
    }
}

fn validate_object(schema: &serde_json::Map<String, Value>, value: &Value) -> bool {
    if let Some(types) = schema.get("type") {
        if !type_matches(types, value) {
            return false;
        }
    }
    if let Some(constant) = schema.get("const") {
        if !json_equal(constant, value) {
            return false;
        }
    }
    if let Some(Value::Array(variants)) = schema.get("enum") {
        if !variants.iter().any(|variant| json_equal(variant, value)) {
            return false;
        }
    }
    if let Some(Value::Array(any_of)) = schema.get("anyOf") {
        if !any_of.iter().any(|variant| validate(variant, value)) {
            return false;
        }
    }
    if let Some(Value::Array(all_of)) = schema.get("allOf") {
        if !all_of.iter().all(|variant| validate(variant, value)) {
            return false;
        }
    }
    if let Some(not) = schema.get("not") {
        if validate(not, value) {
            return false;
        }
    }
    if let Some(condition) = schema.get("if") {
        let passes = validate(condition, value);
        if passes {
            if let Some(then) = schema.get("then") {
                if !validate(then, value) {
                    return false;
                }
            }
        } else if let Some(otherwise) = schema.get("else") {
            if !validate(otherwise, value) {
                return false;
            }
        }
    }
    if !validate_numeric(schema, value) || !validate_string(schema, value) {
        return false;
    }
    if !validate_array(schema, value) || !validate_object_members(schema, value) {
        return false;
    }
    true
}

fn type_matches(types: &Value, value: &Value) -> bool {
    match types {
        Value::String(single) => single_type_matches(single, value),
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_str)
            .any(|single| single_type_matches(single, value)),
        _ => true,
    }
}

fn single_type_matches(type_: &str, value: &Value) -> bool {
    match type_ {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "integer" => value
            .as_f64()
            .is_some_and(|n| n.fract() == 0.0 && n.is_finite()),
        "number" => value.is_number(),
        _ => true,
    }
}

/// JSON equality with the numeric semantics JavaScript uses: `1` equals `1.0`.
fn json_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| json_equal(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| json_equal(x, y)))
        }
        _ => left == right,
    }
}

fn validate_numeric(schema: &serde_json::Map<String, Value>, value: &Value) -> bool {
    let Some(number) = value.as_f64() else {
        return true;
    };
    if let Some(minimum) = schema.get("minimum").and_then(Value::as_f64) {
        if number < minimum {
            return false;
        }
    }
    if let Some(maximum) = schema.get("maximum").and_then(Value::as_f64) {
        if number > maximum {
            return false;
        }
    }
    if let Some(multiple) = schema.get("multipleOf").and_then(Value::as_f64) {
        if multiple != 0.0 && (number / multiple).fract() != 0.0 {
            return false;
        }
    }
    true
}

fn validate_string(schema: &serde_json::Map<String, Value>, value: &Value) -> bool {
    let Some(text) = value.as_str() else {
        return true;
    };
    // Projected length constraints come from UTF-16 native semantics; the
    // projection already limits them to the ASCII-compatible cases.
    let length = text.chars().count() as u64;
    if let Some(min) = schema.get("minLength").and_then(Value::as_u64) {
        if length < min {
            return false;
        }
    }
    if let Some(max) = schema.get("maxLength").and_then(Value::as_u64) {
        if length > max {
            return false;
        }
    }
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        if let Ok(regex) = regex::Regex::new(pattern) {
            if !regex.is_match(text) {
                return false;
            }
        }
    }
    true
}

fn validate_array(schema: &serde_json::Map<String, Value>, value: &Value) -> bool {
    let Some(items) = value.as_array() else {
        return true;
    };
    if let Some(min) = schema.get("minItems").and_then(Value::as_u64) {
        if (items.len() as u64) < min {
            return false;
        }
    }
    if let Some(max) = schema.get("maxItems").and_then(Value::as_u64) {
        if (items.len() as u64) > max {
            return false;
        }
    }
    if let Some(Value::Array(prefix)) = schema.get("prefixItems") {
        for (index, item_schema) in prefix.iter().enumerate() {
            if let Some(item) = items.get(index) {
                if !validate(item_schema, item) {
                    return false;
                }
            }
        }
        if schema.get("items").and_then(Value::as_bool) == Some(false) && items.len() > prefix.len()
        {
            return false;
        }
    }
    if let Some(item_schema) = schema.get("items") {
        if item_schema.is_object() || item_schema.is_boolean() {
            let start = schema
                .get("prefixItems")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            for item in items.iter().skip(start) {
                if !validate(item_schema, item) {
                    return false;
                }
            }
        }
    }
    true
}

fn validate_object_members(schema: &serde_json::Map<String, Value>, value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return true;
    };
    if let Some(Value::Array(required)) = schema.get("required") {
        for key in required.iter().filter_map(Value::as_str) {
            if !object.contains_key(key) {
                return false;
            }
        }
    }
    if let Some(Value::Object(properties)) = schema.get("properties") {
        for (key, property_schema) in properties {
            if let Some(member) = object.get(key) {
                if !validate(property_schema, member) {
                    return false;
                }
            }
        }
    }
    if let Some(property_names) = schema.get("propertyNames") {
        for key in object.keys() {
            if !validate(property_names, &Value::String(key.clone())) {
                return false;
            }
        }
    }
    let empty = serde_json::Map::new();
    let patterns: &serde_json::Map<String, Value> = schema
        .get("patternProperties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for (key, member) in object {
        let mut covered = schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| properties.contains_key(key));
        for (pattern, pattern_schema) in patterns {
            let matches = regex::Regex::new(pattern)
                .map(|regex| regex.is_match(key))
                .unwrap_or(false);
            if matches {
                covered = true;
                if !validate(pattern_schema, member) {
                    return false;
                }
            }
        }
        if !covered {
            if let Some(additional) = schema.get("additionalProperties") {
                if !validate(additional, member) {
                    return false;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn boolean_schemas() {
        assert!(validate(&Value::Bool(true), &json!(1)));
        assert!(!validate(&Value::Bool(false), &json!(1)));
    }

    #[test]
    fn type_and_const() {
        assert!(validate(&json!({"type": "string"}), &json!("x")));
        assert!(!validate(&json!({"type": "string"}), &json!(1)));
        assert!(validate(&json!({"const": 1}), &json!(1.0)));
        assert!(validate(&json!({"type": ["string", "null"]}), &Value::Null));
    }

    #[test]
    fn object_members() {
        let schema = json!({
            "type": "object",
            "properties": {"a": {"type": "number"}},
            "required": ["a"],
            "additionalProperties": {"type": "null"},
        });
        assert!(validate(&schema, &json!({"a": 1, "b": null})));
        assert!(!validate(&schema, &json!({"a": 1, "b": 2})));
        assert!(!validate(&schema, &json!({})));
    }

    #[test]
    fn tuple_and_items() {
        let schema = json!({
            "type": "array",
            "prefixItems": [{"type": "string"}],
            "items": false,
            "minItems": 1,
            "maxItems": 1,
        });
        assert!(validate(&schema, &json!(["x"])));
        assert!(!validate(&schema, &json!([])));
        assert!(!validate(&schema, &json!(["x", "y"])));
    }
}
