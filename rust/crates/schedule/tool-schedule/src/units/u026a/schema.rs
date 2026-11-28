//! Exact model-facing parameter and output JSON schemas, plus the enforced
//! schema subset needed to validate calls before dispatch.

use serde_json::{Map, Value, json};

use crate::units::u026a::copy::*;

fn string_schema(description: Option<String>) -> Value {
    let mut node = Map::new();
    node.insert("type".into(), json!("string"));
    if let Some(description) = description {
        node.insert("description".into(), json!(description));
    }
    Value::Object(node)
}

fn integer_schema(description: Option<String>) -> Value {
    let mut node = Map::new();
    node.insert("type".into(), json!("integer"));
    if let Some(description) = description {
        node.insert("description".into(), json!(description));
    }
    Value::Object(node)
}

fn boolean_schema(description: Option<String>) -> Value {
    let mut node = Map::new();
    node.insert("type".into(), json!("boolean"));
    if let Some(description) = description {
        node.insert("description".into(), json!(description));
    }
    Value::Object(node)
}

fn enum_string_schema(values: &[&str], description: Option<String>) -> Value {
    let mut node = Map::new();
    node.insert("type".into(), json!("string"));
    if let Some(description) = description {
        node.insert("description".into(), json!(description));
    }
    node.insert("enum".into(), json!(values));
    Value::Object(node)
}

fn parameter_root(properties: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let mut props = Map::new();
    for (name, schema) in properties {
        props.insert(name.to_owned(), schema);
    }
    let mut root = Map::new();
    root.insert("type".into(), json!("object"));
    root.insert("properties".into(), Value::Object(props));
    if !required.is_empty() {
        root.insert("required".into(), json!(required));
    }
    Value::Object(root)
}

pub fn create_parameters(new_session_interval_seconds: u64) -> Value {
    parameter_root(
        vec![
            ("title", string_schema(Some(title_help()))),
            ("prompt", string_schema(Some(PROMPT_HELP.to_owned()))),
            ("rrule", string_schema(Some(RRULE_HELP.to_owned()))),
            (
                "target",
                enum_string_schema(
                    &TARGET_CHOICES,
                    Some(target_help(new_session_interval_seconds)),
                ),
            ),
        ],
        &["title", "prompt", "rrule", "target"],
    )
}

pub fn list_parameters() -> Value {
    parameter_root(
        vec![
            ("active", boolean_schema(Some(LIST_ACTIVE_HELP.to_owned()))),
            ("limit", integer_schema(Some(list_limit_help()))),
            ("offset", integer_schema(Some(LIST_OFFSET_HELP.to_owned()))),
        ],
        &[],
    )
}

pub fn view_parameters() -> Value {
    parameter_root(
        vec![("id", string_schema(Some(TASK_ID_HELP.to_owned())))],
        &["id"],
    )
}

pub fn edit_parameters() -> Value {
    parameter_root(
        vec![
            ("id", string_schema(Some(TASK_ID_HELP.to_owned()))),
            (
                "action",
                enum_string_schema(&["update", "delete"], Some(EDIT_ACTION_HELP.to_owned())),
            ),
            ("title", string_schema(Some(title_help()))),
            ("prompt", string_schema(Some(EDIT_PROMPT_HELP.to_owned()))),
            ("rrule", string_schema(Some(EDIT_RRULE_HELP.to_owned()))),
            (
                "target",
                enum_string_schema(&TARGET_CHOICES, Some(EDIT_TARGET_HELP.to_owned())),
            ),
            ("active", boolean_schema(Some(EDIT_ACTIVE_HELP.to_owned()))),
            (
                "expectedUpdatedAt",
                string_schema(Some(EXPECTED_UPDATED_AT_HELP.to_owned())),
            ),
        ],
        &["id", "action"],
    )
}

fn object_schema(
    properties: Vec<(&str, Value)>,
    required: &[&str],
    additional_properties: bool,
) -> Value {
    let mut props = Map::new();
    for (name, schema) in properties {
        props.insert(name.to_owned(), schema);
    }
    let mut node = Map::new();
    node.insert("type".into(), json!("object"));
    node.insert("additionalProperties".into(), json!(additional_properties));
    node.insert("properties".into(), Value::Object(props));
    if !required.is_empty() {
        node.insert("required".into(), json!(required));
    }
    Value::Object(node)
}

fn const_string(value: &str) -> Value {
    json!({"type":"string","const":value})
}

fn plain_string() -> Value {
    json!({"type":"string"})
}

fn plain_integer() -> Value {
    json!({"type":"integer"})
}

fn session_create_schema() -> Value {
    object_schema(
        vec![("cwd", plain_string()), ("agentPreset", plain_string())],
        &[],
        false,
    )
}

fn target_schema() -> Value {
    json!({
        "oneOf": [
            object_schema(
                vec![
                    ("kind", const_string("session")),
                    ("sessionId", plain_string()),
                ],
                &["kind", "sessionId"],
                false,
            ),
            object_schema(
                vec![
                    ("kind", const_string("new_once")),
                    ("sessionId", plain_string()),
                    ("create", session_create_schema()),
                ],
                &["kind", "sessionId", "create"],
                false,
            ),
            object_schema(
                vec![
                    ("kind", const_string("new")),
                    ("create", session_create_schema()),
                ],
                &["kind", "create"],
                false,
            ),
        ]
    })
}

fn delivery_schema() -> Value {
    object_schema(
        vec![
            ("scheduledAt", plain_string()),
            ("deliveredAt", plain_string()),
            ("targetSessionId", plain_string()),
        ],
        &["scheduledAt", "deliveredAt", "targetSessionId"],
        false,
    )
}

fn common_task_properties() -> Vec<(&'static str, Value)> {
    vec![
        ("id", plain_string()),
        ("title", plain_string()),
        ("prompt", plain_string()),
        ("scheduledAt", plain_string()),
        ("scheduledAtLocal", plain_string()),
        ("target", target_schema()),
        (
            "status",
            json!({"type":"string","enum":["active","paused","ended"]}),
        ),
        ("updatedAt", plain_string()),
        ("lastDelivery", delivery_schema()),
    ]
}

const COMMON_TASK_REQUIRED: [&str; 7] = [
    "id",
    "title",
    "prompt",
    "scheduledAt",
    "scheduledAtLocal",
    "target",
    "status",
];

fn task_branch(
    kind: &str,
    timing_properties: Vec<(&str, Value)>,
    timing_required: &[&str],
) -> Value {
    let mut properties = common_task_properties();
    properties.push(("kind", const_string(kind)));
    properties.extend(timing_properties);
    let mut required = COMMON_TASK_REQUIRED.to_vec();
    required.push("kind");
    required.extend(timing_required.iter().copied());
    object_schema(properties, &required, false)
}

fn task_schema() -> Value {
    json!({
        "oneOf": [
            task_branch("rrule", vec![("rrule", plain_string())], &["rrule"]),
            task_branch(
                "cron",
                vec![("expression", plain_string()), ("timeZone", plain_string())],
                &["expression", "timeZone"],
            ),
            task_branch("every", vec![("everySeconds", plain_integer())], &["everySeconds"]),
            task_branch("after", vec![("afterSeconds", plain_integer())], &["afterSeconds"]),
            task_branch("at", vec![], &[]),
            task_branch(
                "daily",
                vec![("time", plain_string()), ("timeZone", plain_string())],
                &["time", "timeZone"],
            ),
            task_branch(
                "weekly",
                vec![
                    ("time", plain_string()),
                    ("timeZone", plain_string()),
                    ("weekdays", json!({"type":"array","items":{"type":"integer"}})),
                ],
                &["time", "timeZone", "weekdays"],
            ),
        ]
    })
}

fn list_page_schema() -> Value {
    object_schema(
        vec![
            ("items", json!({"type":"array","items":task_schema()})),
            ("shown", plain_integer()),
            ("total", plain_integer()),
            ("limit", plain_integer()),
            ("offset", plain_integer()),
        ],
        &["items", "shown", "total", "limit", "offset"],
        false,
    )
}

fn not_found_schema() -> Value {
    object_schema(
        vec![
            ("id", plain_string()),
            ("code", const_string("schedule_not_found")),
        ],
        &["id", "code"],
        false,
    )
}

fn deleted_schema() -> Value {
    object_schema(
        vec![
            ("id", plain_string()),
            ("deleted", json!({"type":"boolean","const":true})),
        ],
        &["id", "deleted"],
        false,
    )
}

fn conflict_schema() -> Value {
    object_schema(
        vec![
            ("id", plain_string()),
            ("code", const_string("schedule_conflict")),
        ],
        &["id", "code"],
        false,
    )
}

fn error_schema(codes: &[&str]) -> Value {
    object_schema(
        vec![
            ("code", json!({"type":"string","enum":codes})),
            ("message", plain_string()),
        ],
        &["code", "message"],
        false,
    )
}

pub const CALLER_ERROR_CODES: [&str; 2] = ["subagent_session", "internal_error"];
pub const CREATE_ERROR_CODES: [&str; 7] = [
    "invalid_prompt",
    "invalid_rule",
    "invalid_time_zone",
    "not_future",
    "frequency_too_high",
    "subagent_session",
    "internal_error",
];
pub const LIST_ERROR_CODES: [&str; 3] = ["invalid_rule", "subagent_session", "internal_error"];
pub const EDIT_ERROR_CODES: [&str; 8] = [
    "invalid_selector",
    "invalid_prompt",
    "invalid_rule",
    "invalid_time_zone",
    "not_future",
    "frequency_too_high",
    "subagent_session",
    "internal_error",
];

pub fn create_output_schema() -> Value {
    json!({"oneOf":[task_schema(), error_schema(&CREATE_ERROR_CODES)]})
}

pub fn list_output_schema() -> Value {
    json!({"oneOf":[list_page_schema(), error_schema(&LIST_ERROR_CODES)]})
}

pub fn view_output_schema() -> Value {
    json!({"oneOf":[task_schema(), not_found_schema(), error_schema(&CALLER_ERROR_CODES)]})
}

pub fn edit_output_schema() -> Value {
    json!({"oneOf":[
        task_schema(),
        deleted_schema(),
        not_found_schema(),
        conflict_schema(),
        error_schema(&EDIT_ERROR_CODES),
    ]})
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

fn scalar_type_matches(schema_type: &str, value: &Value) -> bool {
    match schema_type {
        "string" => value.is_string(),
        "number" => {
            value.is_number()
                && !value
                    .as_f64()
                    .is_some_and(|v| v == 0.0 && v.is_sign_negative())
        }
        "integer" => value
            .as_number()
            .is_some_and(|number| number.is_i64() || number.is_u64()),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn validate_scalar(node: &Map<String, Value>, value: &Value, path: &str) -> Vec<String> {
    if let Some(allowed) = node.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            return vec![format!(
                "\"{}\" must be one of {}",
                diagnostic_path(path),
                serde_json::to_string(allowed).unwrap_or_else(|_| "[]".to_owned())
            )];
        }
    }
    if let Some(expected) = node.get("const") {
        if expected != value {
            return vec![format!(
                "\"{}\" must be {}",
                diagnostic_path(path),
                serde_json::to_string(expected).unwrap_or_else(|_| "null".to_owned())
            )];
        }
    }
    Vec::new()
}

/// Validate a lossless JSON value against the enforced schema subset used by
/// the TypeScript tool runtime. Diagnostics intentionally use the same strings
/// because executor failures expose them to users and tests.
pub fn validate_json_schema(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    let Some(node) = schema.as_object() else {
        return vec![format!(
            "\"{}\" must be a lossless JSON value",
            diagnostic_path(path)
        )];
    };

    if let Some(branches) = node.get("oneOf").and_then(Value::as_array) {
        let matches = branches
            .iter()
            .filter(|branch| validate_json_schema(branch, value, path).is_empty())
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

    let Some(schema_type) = node.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };

    match schema_type {
        "object" => {
            let Some(object) = value.as_object() else {
                return vec![format!("\"{}\" must be an object", diagnostic_path(path))];
            };
            let mut violations = Vec::new();
            if let Some(required) = node.get("required").and_then(Value::as_array) {
                for key in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(key) {
                        violations.push(format!(
                            "missing required property \"{}\"",
                            property_path(path, key)
                        ));
                    }
                }
            }
            if let Some(properties) = node.get("properties").and_then(Value::as_object) {
                for (key, child_schema) in properties {
                    if let Some(child) = object.get(key) {
                        violations.extend(validate_json_schema(
                            child_schema,
                            child,
                            &property_path(path, key),
                        ));
                    }
                }
                if node.get("additionalProperties") == Some(&json!(false)) {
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
            let Some(array) = value.as_array() else {
                return vec![format!("\"{}\" must be an array", diagnostic_path(path))];
            };
            let mut violations = Vec::new();
            if let Some(items) = node.get("items") {
                for (index, child) in array.iter().enumerate() {
                    violations.extend(validate_json_schema(
                        items,
                        child,
                        &format!("{path}[{index}]"),
                    ));
                }
            }
            violations
        }
        "string" | "number" | "boolean" | "null" => {
            if scalar_type_matches(schema_type, value) {
                validate_scalar(node, value, path)
            } else {
                vec![format!(
                    "\"{}\" must be a {schema_type}",
                    diagnostic_path(path)
                )]
            }
        }
        "integer" => {
            let integer = value.as_number().is_some_and(|number| {
                !number
                    .as_f64()
                    .is_some_and(|value| value == 0.0 && value.is_sign_negative())
                    && (number.is_i64()
                        || number.is_u64()
                        || number
                            .as_f64()
                            .is_some_and(|number| number.is_finite() && number.fract() == 0.0))
            });
            if integer {
                validate_scalar(node, value, path)
            } else {
                vec![format!("\"{}\" must be an integer", diagnostic_path(path))]
            }
        }
        _ => Vec::new(),
    }
}
