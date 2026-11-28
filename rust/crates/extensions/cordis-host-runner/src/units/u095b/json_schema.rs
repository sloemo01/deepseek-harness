//! Enforced JSON Schema subset used by inspect manifests.
//!
//! Ported from `packages/core/tools/src/json-schema.ts` because the inspect registry owns the
//! same externally visible validation diagnostics. `serde_json::Value` is already lossless JSON,
//! so the JavaScript realm/prototype checks reduce to structural validation in Rust.

use serde_json::Value;

const CONSTRAINT_KEYS: &[&str] = &[
    "type",
    "oneOf",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "const",
];
const ANNOTATION_KEYS: &[&str] = &["description", "title", "default", "examples"];
const SCHEMA_TYPES: &[&str] = &[
    "object", "array", "string", "number", "integer", "boolean", "null",
];

fn schema_type(node: &Value) -> Option<&str> {
    node.get("type").and_then(Value::as_str)
}

fn scalar_matches(schema_type: &str, value: &Value) -> bool {
    match schema_type {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn check_schema_node(node: &Value, path: &str, violations: &mut Vec<String>) {
    let Some(record) = node.as_object() else {
        violations.push(format!("{path} must be a schema object"));
        return;
    };
    for key in record.keys() {
        if CONSTRAINT_KEYS.contains(&key.as_str()) || ANNOTATION_KEYS.contains(&key.as_str()) {
            continue;
        }
        violations.push(format!(
            "{path}.{key} is not a supported keyword (subset: type/oneOf/properties/required/additionalProperties/items/enum/const + annotations)"
        ));
    }
    if record.contains_key("description") && !record["description"].is_string() {
        violations.push(format!("{path}.description must be a string"));
    }
    if record.contains_key("title") && !record["title"].is_string() {
        violations.push(format!("{path}.title must be a string"));
    }

    let has_type = record.contains_key("type");
    let has_one_of = record.contains_key("oneOf");
    if has_type && has_one_of {
        violations.push(format!("{path} cannot declare both type and oneOf"));
        return;
    }
    if !has_type && !has_one_of {
        for key in [
            "properties",
            "required",
            "additionalProperties",
            "items",
            "enum",
            "const",
        ] {
            if record.contains_key(key) {
                violations.push(format!("{path}.{key} requires type or oneOf"));
            }
        }
        return;
    }

    if has_one_of {
        for key in [
            "properties",
            "required",
            "additionalProperties",
            "items",
            "enum",
            "const",
        ] {
            if record.contains_key(key) {
                violations.push(format!("{path}.{key} is not supported beside oneOf"));
            }
        }
        match record.get("oneOf").and_then(Value::as_array) {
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

    let type_value = record.get("type");
    let Some(kind) = type_value.and_then(Value::as_str) else {
        violations.push(if type_value.is_some_and(Value::is_array) {
            format!("{path}.type must be a single type string (type arrays are not supported)")
        } else {
            format!("{path}.type must be one of {}", SCHEMA_TYPES.join("/"))
        });
        return;
    };
    if !SCHEMA_TYPES.contains(&kind) {
        violations.push(format!(
            "{path}.type must be one of {}",
            SCHEMA_TYPES.join("/")
        ));
        return;
    }

    let allowed_for: &[(&str, &[&str])] = &[
        ("properties", &["object"]),
        ("required", &["object"]),
        ("additionalProperties", &["object"]),
        ("items", &["array"]),
        ("enum", &["string", "number", "integer", "boolean", "null"]),
        ("const", &["string", "number", "integer", "boolean", "null"]),
    ];
    for (key, types) in allowed_for {
        if record.contains_key(*key) && !types.contains(&kind) {
            violations.push(format!("{path}.{key} is not supported on type \"{kind}\""));
        }
    }

    match kind {
        "object" => {
            let properties = record.get("properties");
            if let Some(required) = record.get("required") {
                if !required
                    .as_array()
                    .is_some_and(|entries| entries.iter().all(Value::is_string))
                {
                    violations.push(format!("{path}.required must be an array of strings"));
                } else if let Some(required) = required.as_array() {
                    for key in required.iter().filter_map(Value::as_str) {
                        if !properties
                            .and_then(Value::as_object)
                            .is_some_and(|p| p.contains_key(key))
                        {
                            violations.push(format!(
                                "{path}.required names \"{key}\" which is not in properties"
                            ));
                        }
                    }
                }
            }
            if record.contains_key("additionalProperties")
                && !record["additionalProperties"].is_boolean()
            {
                violations.push(format!("{path}.additionalProperties must be a boolean"));
            }
            if let Some(properties) = properties {
                match properties.as_object() {
                    Some(properties) => {
                        for (key, child) in properties {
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
            if let Some(items) = record.get("items") {
                check_schema_node(items, &format!("{path}.items"), violations);
            }
        }
        "string" | "number" | "integer" | "boolean" | "null" => {
            if let Some(allowed) = record.get("enum") {
                let valid = allowed.as_array().is_some_and(|entries| {
                    !entries.is_empty() && entries.iter().all(|entry| scalar_matches(kind, entry))
                });
                if !valid {
                    violations.push(format!(
                        "{path}.enum must be a non-empty array of {kind} values"
                    ));
                }
            }
            if let Some(constant) = record.get("const") {
                if !scalar_matches(kind, constant) {
                    violations.push(format!("{path}.const must be a {kind} value"));
                } else if let Some(allowed) = record.get("enum").and_then(Value::as_array) {
                    if !allowed.iter().any(|entry| entry == constant) {
                        violations.push(format!(
                            "{path}.const must be one of {path}.enum when both are declared"
                        ));
                    }
                }
            }
        }
        _ => {}
    }
}

/// Validate that a raw schema belongs to the enforced subset. Returns every violation in walk order.
pub fn validate_supported_json_schema(schema: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    check_schema_node(schema, "schema", &mut violations);
    violations
}

fn scalar_value_violations(node: &Value, value: &Value, path: &str) -> Vec<String> {
    if let Some(allowed) = node.get("enum").and_then(Value::as_array) {
        if !allowed.iter().any(|entry| entry == value) {
            return vec![format!(
                "\"{path}\" must be one of {}",
                serde_json::to_string(allowed).unwrap_or_else(|_| "[]".into())
            )];
        }
    }
    if let Some(constant) = node.get("const") {
        if constant != value {
            return vec![format!(
                "\"{path}\" must be {}",
                serde_json::to_string(constant).unwrap_or_else(|_| "null".into())
            )];
        }
    }
    Vec::new()
}

fn property_path(path: &str, key: &str) -> String {
    format!("{path}.{key}")
}

/// Validate a candidate value against an asserted schema, returning path-qualified violations.
pub fn validate_json_schema_value(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
        let matches = branches
            .iter()
            .filter(|branch| validate_json_schema_value(branch, value, path).is_empty())
            .count();
        return if matches == 1 {
            Vec::new()
        } else {
            vec![format!(
                "\"{path}\" must match exactly one oneOf branch (matched {matches})"
            )]
        };
    }
    match schema_type(schema) {
        None => Vec::new(),
        Some("object") => {
            let Some(object) = value.as_object() else {
                return vec![format!("\"{path}\" must be an object")];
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
                for (key, child) in properties {
                    if let Some(entry) = object.get(key) {
                        violations.extend(validate_json_schema_value(
                            child,
                            entry,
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
            } else if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                for key in object.keys() {
                    violations.push(format!(
                        "\"{}\" is not a declared property (additionalProperties: false)",
                        property_path(path, key)
                    ));
                }
            }
            violations
        }
        Some("array") => {
            let Some(entries) = value.as_array() else {
                return vec![format!("\"{path}\" must be an array")];
            };
            let mut violations = Vec::new();
            if let Some(items) = schema.get("items") {
                for (index, entry) in entries.iter().enumerate() {
                    violations.extend(validate_json_schema_value(
                        items,
                        entry,
                        &format!("{path}[{index}]"),
                    ));
                }
            }
            violations
        }
        Some(kind @ ("string" | "number" | "integer" | "boolean" | "null")) => {
            let valid = match kind {
                "string" => value.is_string(),
                "number" => value.is_number(),
                "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
                "boolean" => value.is_boolean(),
                "null" => value.is_null(),
                _ => unreachable!(),
            };
            if !valid {
                vec![format!("\"{path}\" must be a {kind}")]
            } else {
                scalar_value_violations(schema, value, path)
            }
        }
        Some(_) => vec![format!("\"{path}\" must be a lossless JSON value")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_exact_object_subset() {
        let schema = json!({"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false});
        assert!(validate_supported_json_schema(&schema).is_empty());
        assert!(validate_json_schema_value(&schema, &json!({"name":"x"}), "input").is_empty());
        assert_eq!(
            validate_json_schema_value(&schema, &json!({"extra":1}), "input"),
            [
                "missing required property \"input.name\"",
                "\"input.extra\" is not a declared property (additionalProperties: false)"
            ]
        );
    }
}
