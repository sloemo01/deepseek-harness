//! Enforced JSON Schema subset shared by tool outputs, generated PTC mode
//! types, subagents, and workflows.
//!
//! This is the Rust analogue of `packages/core/tools/src/json-schema.ts`.
//! JavaScript realm/prototype checks are unnecessary at this boundary because
//! `serde_json::Value` is already exactly lossless JSON data; the supported
//! keyword combinations and diagnostics intentionally mirror the TypeScript
//! implementation.

use std::fmt;

use dsh_prelude::serde_json::Value;

pub const UNSUPPORTED_SCHEMA: &str = "UNSUPPORTED_SCHEMA";

const CONSTRAINT_KEYWORDS: &[&str] = &[
    "type",
    "oneOf",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "const",
];
const ANNOTATION_KEYWORDS: &[&str] = &["description", "title", "default", "examples"];
const SCHEMA_TYPES: &[&str] = &[
    "object", "array", "string", "number", "integer", "boolean", "null",
];
const ONE_OF_SIBLING_KEYWORDS: &[&str] = &[
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "const",
];

/// Error thrown when a raw schema falls outside the enforced subset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonSchemaError {
    pub violations: Vec<String>,
}

impl JsonSchemaError {
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }
}

impl fmt::Display for JsonSchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported JSON schema: {}", self.violations.join("; "))
    }
}

impl std::error::Error for JsonSchemaError {}

fn is_json_number(value: &Value) -> bool {
    let Some(number) = value.as_number() else {
        return false;
    };
    if let Some(f) = number.as_f64() {
        f.is_finite() && !(f == 0.0 && f.is_sign_negative())
    } else {
        true
    }
}

fn scalar_matches(schema_type: &str, value: &Value) -> bool {
    match schema_type {
        "string" => value.is_string(),
        "number" => is_json_number(value),
        "integer" => {
            is_json_number(value)
                && value
                    .as_f64()
                    .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn check_object_schema_tail(
    node: &dsh_prelude::serde_json::Map<String, Value>,
    path: &str,
    violations: &mut Vec<String>,
) {
    if let Some(required) = node.get("required") {
        match required.as_array() {
            Some(entries) if entries.iter().all(Value::is_string) => {
                let empty = dsh_prelude::serde_json::Map::new();
                let declared = node
                    .get("properties")
                    .and_then(Value::as_object)
                    .unwrap_or(&empty);
                for key in entries.iter().filter_map(Value::as_str) {
                    if !declared.contains_key(key) {
                        violations.push(format!(
                            "{path}.required names \"{key}\" which is not in properties"
                        ));
                    }
                }
            }
            _ => violations.push(format!("{path}.required must be an array of strings")),
        }
    }
    if let Some(additional) = node.get("additionalProperties")
        && !additional.is_boolean()
    {
        violations.push(format!("{path}.additionalProperties must be a boolean"));
    }
}

fn scalar_type_allowed(keyword: &str, schema_type: &str) -> bool {
    match keyword {
        "properties" | "required" | "additionalProperties" => schema_type == "object",
        "items" => schema_type == "array",
        "enum" | "const" => matches!(
            schema_type,
            "string" | "number" | "integer" | "boolean" | "null"
        ),
        _ => false,
    }
}

fn check_schema_node(node: &Value, path: &str, violations: &mut Vec<String>) {
    let Some(map) = node.as_object() else {
        violations.push(format!("{path} must be a schema object"));
        return;
    };

    for key in map.keys() {
        if CONSTRAINT_KEYWORDS.contains(&key.as_str()) {
            continue;
        }
        if ANNOTATION_KEYWORDS.contains(&key.as_str()) {
            // Every serde_json::Value is already lossless JSON.
            continue;
        }
        violations.push(format!(
            "{path}.{key} is not a supported keyword (subset: type/oneOf/properties/required/additionalProperties/items/enum/const + annotations)"
        ));
    }
    if let Some(description) = map.get("description")
        && !description.is_string()
    {
        violations.push(format!("{path}.description must be a string"));
    }
    if let Some(title) = map.get("title")
        && !title.is_string()
    {
        violations.push(format!("{path}.title must be a string"));
    }

    let has_type = map.contains_key("type");
    let has_one_of = map.contains_key("oneOf");
    if has_type && has_one_of {
        violations.push(format!("{path} cannot declare both type and oneOf"));
        return;
    }
    if !has_type && !has_one_of {
        for key in ONE_OF_SIBLING_KEYWORDS {
            if map.contains_key(*key) {
                violations.push(format!("{path}.{key} requires type or oneOf"));
            }
        }
        return;
    }

    if has_one_of {
        for key in ONE_OF_SIBLING_KEYWORDS {
            if map.contains_key(*key) {
                violations.push(format!("{path}.{key} is not supported beside oneOf"));
            }
        }
        match map.get("oneOf").and_then(Value::as_array) {
            Some(branches) if branches.len() >= 2 => {
                for (index, branch) in branches.iter().enumerate() {
                    check_schema_node(branch, &format!("{path}.oneOf[{index}]"), violations);
                }
            }
            _ => violations.push(format!(
                "{path}.oneOf must be an array of at least two schemas"
            )),
        }
        return;
    }

    let type_value = map.get("type").expect("has_type checked");
    let Some(schema_type) = type_value.as_str().filter(|t| SCHEMA_TYPES.contains(t)) else {
        if type_value.is_array() {
            violations.push(format!(
                "{path}.type must be a single type string (type arrays are not supported)"
            ));
        } else {
            violations.push(format!(
                "{path}.type must be one of {}",
                SCHEMA_TYPES.join("/")
            ));
        }
        return;
    };

    for key in [
        "properties",
        "required",
        "additionalProperties",
        "items",
        "enum",
        "const",
    ] {
        if map.contains_key(key) && !scalar_type_allowed(key, schema_type) {
            violations.push(format!(
                "{path}.{key} is not supported on type \"{schema_type}\""
            ));
        }
    }

    match schema_type {
        "object" => {
            check_object_schema_tail(map, path, violations);
            if let Some(properties) = map.get("properties") {
                match properties.as_object() {
                    Some(entries) => {
                        for (key, child) in entries {
                            check_schema_node(
                                child,
                                &format!("{path}.properties.{key}"),
                                violations,
                            );
                        }
                    }
                    None => {
                        violations.push(format!("{path}.properties must be an object of schemas"))
                    }
                }
            }
        }
        "array" => {
            if let Some(items) = map.get("items") {
                check_schema_node(items, &format!("{path}.items"), violations);
            }
        }
        "string" | "number" | "integer" | "boolean" | "null" => {
            let enum_valid = match map.get("enum") {
                Some(value) => match value.as_array() {
                    Some(entries) => {
                        !entries.is_empty()
                            && entries
                                .iter()
                                .all(|entry| scalar_matches(schema_type, entry))
                    }
                    None => false,
                },
                None => false,
            };
            if map.contains_key("enum") && !enum_valid {
                violations.push(format!(
                    "{path}.enum must be a non-empty array of {schema_type} values"
                ));
            }
            if let Some(declared_const) = map.get("const") {
                if !scalar_matches(schema_type, declared_const) {
                    violations.push(format!("{path}.const must be a {schema_type} value"));
                } else if enum_valid
                    && !map
                        .get("enum")
                        .and_then(Value::as_array)
                        .expect("enum_valid")
                        .contains(declared_const)
                {
                    violations.push(format!(
                        "{path}.const must be one of {path}.enum when both are declared"
                    ));
                }
            }
        }
        _ => unreachable!("schema_type was checked against SCHEMA_TYPES"),
    }
}

/// Assert that an arbitrary raw schema uses only the enforced subset.
pub fn assert_supported_json_schema(schema: &Value) -> Result<(), JsonSchemaError> {
    let mut violations = Vec::new();
    check_schema_node(schema, "schema", &mut violations);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(JsonSchemaError::new(violations))
    }
}

/// Assert the enforced subset plus the object-root constraint retained by
/// structured outputs.
pub fn assert_object_json_schema(schema: &Value) -> Result<(), JsonSchemaError> {
    let mut violations = Vec::new();
    check_schema_node(schema, "schema", &mut violations);
    if violations.is_empty() && schema.get("type").and_then(Value::as_str) != Some("object") {
        violations
            .push("schema.type must be \"object\" (structured output is object-rooted)".to_owned());
    }
    if violations.is_empty() {
        Ok(())
    } else {
        Err(JsonSchemaError::new(violations))
    }
}

fn diagnostic_path(path: &str) -> &str {
    if path.is_empty() { "arguments" } else { path }
}

fn property_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn check_scalar_value(node: &Value, value: &Value, path: &str) -> Vec<String> {
    if let Some(allowed) = node.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return vec![format!(
            "\"{}\" must be one of {}",
            diagnostic_path(path),
            dsh_prelude::serde_json::to_string(allowed).unwrap_or_else(|_| "[]".into())
        )];
    }
    if let Some(constant) = node.get("const")
        && value != constant
    {
        return vec![format!(
            "\"{}\" must be {}",
            diagnostic_path(path),
            dsh_prelude::serde_json::to_string(constant).unwrap_or_else(|_| "null".into())
        )];
    }
    Vec::new()
}

fn validate_value(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
        let matches = branches
            .iter()
            .filter(|branch| validate_value(branch, value, path).is_empty())
            .count();
        return if matches == 1 {
            Vec::new()
        } else {
            vec![format!(
                "\"{}\" must match exactly one oneOf branch (matched {matches})",
                diagnostic_path(path)
            )]
        };
    }

    let Some(schema_type) = schema.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };

    match schema_type {
        "object" => {
            let Some(object) = value.as_object() else {
                return vec![format!("\"{}\" must be an object", diagnostic_path(path))];
            };
            let mut violations = Vec::new();
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for key in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(key) {
                        violations.push(format!(
                            "missing required property \"{}\"",
                            property_path(path, key)
                        ));
                    }
                }
            }
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (key, child_schema) in properties {
                    if let Some(child) = object.get(key) {
                        violations.extend(validate_value(
                            child_schema,
                            child,
                            &property_path(path, key),
                        ));
                    }
                }
                if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                    for key in object.keys() {
                        if !properties.contains_key(key) {
                            violations.push(format!(
                                "\"{}\" is not a declared property (additionalProperties: false)",
                                property_path(path, key)
                            ));
                        }
                    }
                }
            }
            violations
        }
        "array" => {
            let Some(items) = value.as_array() else {
                return vec![format!("\"{}\" must be an array", diagnostic_path(path))];
            };
            let mut violations = Vec::new();
            if let Some(item_schema) = schema.get("items") {
                for (index, child) in items.iter().enumerate() {
                    violations.extend(validate_value(
                        item_schema,
                        child,
                        &format!("{path}[{index}]"),
                    ));
                }
            }
            violations
        }
        "string" => {
            if value.is_string() {
                check_scalar_value(schema, value, path)
            } else {
                vec![format!("\"{}\" must be a string", diagnostic_path(path))]
            }
        }
        "number" => {
            if !value.is_number() {
                vec![format!("\"{}\" must be a number", diagnostic_path(path))]
            } else if !is_json_number(value) {
                vec![format!(
                    "\"{}\" must be a finite JSON number",
                    diagnostic_path(path)
                )]
            } else {
                check_scalar_value(schema, value, path)
            }
        }
        "integer" => {
            if !is_json_number(value) || !value.as_f64().is_some_and(|number| number.fract() == 0.0)
            {
                vec![format!("\"{}\" must be an integer", diagnostic_path(path))]
            } else {
                check_scalar_value(schema, value, path)
            }
        }
        "boolean" => {
            if value.is_boolean() {
                check_scalar_value(schema, value, path)
            } else {
                vec![format!("\"{}\" must be a boolean", diagnostic_path(path))]
            }
        }
        "null" => {
            if value.is_null() {
                check_scalar_value(schema, value, path)
            } else {
                vec![format!("\"{}\" must be null", diagnostic_path(path))]
            }
        }
        _ => vec![format!(
            "\"{}\" must be a lossless JSON value",
            diagnostic_path(path)
        )],
    }
}

/// Validate a candidate value against an asserted raw schema. Returns all
/// path-qualified violations in walk order; empty means valid.
pub fn validate_json_schema_value(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    validate_value(schema, value, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn schema_subset_reports_unsupported_keywords() {
        let err = assert_supported_json_schema(&json!({
            "type": "object",
            "properties": { "x": { "type": "string", "minLength": 2 } },
            "required": ["missing"]
        }))
        .unwrap_err();
        assert!(
            err.violations
                .iter()
                .any(|v| v.contains("minLength is not a supported keyword"))
        );
        assert!(
            err.violations
                .iter()
                .any(|v| v.contains("required names \"missing\""))
        );
    }

    #[test]
    fn value_validation_reports_paths_and_one_of_counts() {
        let schema = json!({
            "type": "object",
            "properties": {
                "kind": { "type": "string", "enum": ["a", "b"] },
                "items": { "type": "array", "items": { "type": "integer" } }
            },
            "required": ["kind", "items"],
            "additionalProperties": false
        });
        let violations = validate_json_schema_value(
            &schema,
            &json!({ "kind": "c", "items": [1, 2.5], "extra": true }),
            "value",
        );
        assert!(
            violations
                .iter()
                .any(|v| v == "\"value.kind\" must be one of [\"a\",\"b\"]")
        );
        assert!(
            violations
                .iter()
                .any(|v| v == "\"value.items[1]\" must be an integer")
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("additionalProperties: false"))
        );

        let union = json!({ "oneOf": [{ "type": "string" }, { "type": "string" }] });
        assert_eq!(
            validate_json_schema_value(&union, &json!("x"), "value"),
            vec!["\"value\" must match exactly one oneOf branch (matched 2)".to_owned()]
        );
    }
}
