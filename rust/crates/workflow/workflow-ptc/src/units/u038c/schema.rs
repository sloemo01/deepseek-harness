//! Enforced JSON Schema subset used by structured workflow children.
//!
//! This is the serde-json projection of `dsh-tools/json-schema.ts`: unsupported
//! or misplaced keywords reject rather than being silently accepted without
//! enforcement.

use dsh_prelude::serde_json;
use serde_json::Value;
use std::error::Error;
use std::fmt::{Display, Formatter};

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

/// Schema violation error carrying every offending path in walk order.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonSchemaError {
    pub violations: Vec<String>,
}

impl JsonSchemaError {
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }
}

impl Display for JsonSchemaError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "unsupported JSON schema: {}",
            self.violations.join("; ")
        )
    }
}

impl Error for JsonSchemaError {}

fn is_json_number(value: &Value) -> bool {
    match value {
        Value::Number(number) => {
            if let Some(float) = number.as_f64() {
                float.is_finite() && !(float == 0.0 && float.is_sign_negative())
            } else {
                // serde_json's arbitrary-precision integers are exact JSON data.
                number.is_i64() || number.is_u64()
            }
        }
        _ => false,
    }
}

fn scalar_matches(schema_type: &str, value: &Value) -> bool {
    match schema_type {
        "string" => value.is_string(),
        "number" => is_json_number(value),
        "integer" => {
            is_json_number(value) && value.as_f64().is_some_and(|number| number.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn scalar_equal(left: &Value, right: &Value) -> bool {
    if left.is_number() && right.is_number() {
        return match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => left == right,
            _ => left == right,
        };
    }
    left == right
}

fn check_schema_node(node: &Value, path: &str, violations: &mut Vec<String>) {
    let Some(record) = node.as_object() else {
        violations.push(format!("{path} must be a schema object"));
        return;
    };

    for key in record.keys() {
        if CONSTRAINT_KEYWORDS.contains(&key.as_str()) {
            continue;
        }
        if ANNOTATION_KEYWORDS.contains(&key.as_str()) {
            // serde_json::Value is already the lossless-JSON boundary used by
            // the native migration; no further annotation walk is needed.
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
        for key in ONE_OF_SIBLING_KEYWORDS {
            if record.contains_key(*key) {
                violations.push(format!("{path}.{key} requires type or oneOf"));
            }
        }
        return;
    }

    if has_one_of {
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
        // The source's explicit stack runs branch frames before this tail.
        for key in ONE_OF_SIBLING_KEYWORDS {
            if record.contains_key(*key) {
                violations.push(format!("{path}.{key} is not supported beside oneOf"));
            }
        }
        return;
    }

    let type_value = &record["type"];
    let Some(schema_type) = type_value
        .as_str()
        .filter(|value| SCHEMA_TYPES.contains(value))
    else {
        violations.push(if type_value.is_array() {
            format!("{path}.type must be a single type string (type arrays are not supported)")
        } else {
            format!("{path}.type must be one of {}", SCHEMA_TYPES.join("/"))
        });
        return;
    };

    let allowed_for: &[(&str, &[&str])] = &[
        ("properties", &["object"]),
        ("required", &["object"]),
        ("additionalProperties", &["object"]),
        ("items", &["array"]),
        ("enum", &["string", "number", "integer", "boolean", "null"]),
        ("const", &["string", "number", "integer", "boolean", "null"]),
    ];
    for (key, types) in allowed_for {
        if record.contains_key(*key) && !types.contains(&schema_type) {
            violations.push(format!(
                "{path}.{key} is not supported on type \"{schema_type}\""
            ));
        }
    }

    match schema_type {
        "object" => {
            if let Some(properties) = record.get("properties") {
                if let Some(entries) = properties.as_object() {
                    for (name, child) in entries {
                        check_schema_node(child, &format!("{path}.properties.{name}"), violations);
                    }
                } else {
                    violations.push(format!("{path}.properties must be an object of schemas"));
                }
            }
            if let Some(required) = record.get("required") {
                match required.as_array() {
                    Some(entries) if entries.iter().all(Value::is_string) => {
                        let properties = record.get("properties").and_then(Value::as_object);
                        for key in entries.iter().filter_map(Value::as_str) {
                            let declared =
                                properties.is_some_and(|properties| properties.contains_key(key));
                            if !declared {
                                violations.push(format!(
                                    "{path}.required names \"{key}\" which is not in properties"
                                ));
                            }
                        }
                    }
                    _ => violations.push(format!("{path}.required must be an array of strings")),
                }
            }
            if record.contains_key("additionalProperties")
                && !record["additionalProperties"].is_boolean()
            {
                violations.push(format!("{path}.additionalProperties must be a boolean"));
            }
        }
        "array" => {
            if let Some(items) = record.get("items") {
                check_schema_node(items, &format!("{path}.items"), violations);
            }
        }
        "string" | "number" | "integer" | "boolean" | "null" => {
            let enum_valid = match record.get("enum") {
                Some(Value::Array(values)) => {
                    !values.is_empty()
                        && values
                            .iter()
                            .all(|entry| scalar_matches(schema_type, entry))
                }
                _ => false,
            };
            if record.contains_key("enum") && !enum_valid {
                violations.push(format!(
                    "{path}.enum must be a non-empty array of {schema_type} values"
                ));
            }
            if let Some(constant) = record.get("const") {
                if !scalar_matches(schema_type, constant) {
                    violations.push(format!("{path}.const must be a {schema_type} value"));
                } else if enum_valid {
                    let allowed = record["enum"]
                        .as_array()
                        .expect("enum validity implies an array");
                    if !allowed.iter().any(|entry| scalar_equal(entry, constant)) {
                        violations.push(format!(
                            "{path}.const must be one of {path}.enum when both are declared"
                        ));
                    }
                }
            }
        }
        _ => unreachable!("schema_type was narrowed from the closed SCHEMA_TYPES table"),
    }
}

/// Assert the enforced subset without imposing a root type. Annotation-only
/// schemas are the standard unconstrained-JSON form.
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
/// workflow structured outputs.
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

#[cfg(test)]
mod tests {
    use super::assert_object_json_schema;
    use super::serde_json::json;

    #[test]
    fn accepts_object_rooted_subset() {
        assert_object_json_schema(&json!({
            "type": "object",
            "properties": {
                "files": {"type": "array", "items": {"type": "string"}},
                "count": {"type": "integer", "enum": [1, 2]}
            },
            "required": ["files"],
            "additionalProperties": false
        }))
        .expect("schema subset is accepted");
    }

    #[test]
    fn rejects_unsupported_keywords_and_non_object_roots() {
        let error = assert_object_json_schema(&json!({"type": "object", "pattern": "x"}))
            .expect_err("unsupported keyword rejects");
        assert!(
            error
                .violations
                .iter()
                .any(|item| item.contains("schema.pattern"))
        );
        let error = assert_object_json_schema(&json!({"type": "array"}))
            .expect_err("non-object root rejects");
        assert!(
            error
                .violations
                .iter()
                .any(|item| item.contains("object-rooted"))
        );
    }

    #[test]
    fn one_of_branch_violations_precede_the_sibling_tail() {
        let error = super::assert_supported_json_schema(&json!({
            "oneOf": [
                {"type": "object", "pattern": "x"},
                {"type": "array", "items": 3}
            ],
            "properties": {}
        }))
        .expect_err("invalid oneOf schema");
        assert_eq!(
            error.violations,
            vec![
                "schema.oneOf[0].pattern is not a supported keyword (subset: type/oneOf/properties/required/additionalProperties/items/enum/const + annotations)",
                "schema.oneOf[1].items must be a schema object",
                "schema.properties is not supported beside oneOf",
            ]
        );
    }
}
