//! Model-visible tool schemas and soft argument validation.
//!
//! The JSON values in this module are the exact projections produced by
//! `defineTool` in the TypeScript oracle. Root parameter objects intentionally
//! omit `additionalProperties`: the author-facing schema DSL defines an
//! implicit open object root.

use dsh_prelude::serde_json::{Value, json};

use super::pagination::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};

/// Cordis plugin identity.
pub const PLUGIN_NAME: &str = "tool-session-list";

/// Services needed for header-only listing and live metadata.
pub const INJECT: [&str; 5] = [
    "tools",
    "sessions",
    "sessionQuery",
    "workspaceRegistry",
    "sessionProjections",
];

/// Model-facing description of `list_workspace`.
pub const LIST_WORKSPACE_DESCRIPTION: &str = "List workspaces in registry order, including empty workspaces. Returns IDs, titles, paths, and creation and update times.";

/// Model-facing description of `list_session`.
pub const LIST_SESSION_DESCRIPTION: &str = "List non-subagent sessions by latest human prompt time, newest first, then by ID. Returns IDs, available titles, and ISO creation and update times. Missing activity metadata uses creation time; unavailable titles are null.";

fn limit_description() -> String {
    format!(
        "Maximum entries to return, from 1 to {MAX_PAGE_LIMIT}. Defaults to {DEFAULT_PAGE_LIMIT}."
    )
}

fn pagination_properties() -> Value {
    json!({
        "limit": {
            "type": "integer",
            "description": limit_description(),
        },
        "offset": {
            "type": "integer",
            "description": "Number of matching entries to skip. Defaults to 0.",
        },
    })
}

/// Compiled parameter schema of `list_workspace`.
pub fn workspace_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": pagination_properties(),
    })
}

/// Compiled parameter schema of `list_session`.
pub fn session_parameters_schema() -> Value {
    let mut properties = pagination_properties();
    let object = properties
        .as_object_mut()
        .expect("pagination properties are an object");
    // JavaScript object spread insertion order is workspace_id, archived,
    // then the spread pagination keys. `preserve_order` is active in this
    // workspace's serde_json build, so construct in that exact order rather
    // than inserting after pagination.
    let mut ordered = serde_json::Map::new();
    ordered.insert(
        "workspace_id".to_owned(),
        json!({
            "type": "string",
            "description": "Workspace ID from list_workspace. Lists only its member sessions. Omit to list sessions in every workspace and outside all workspaces.",
        }),
    );
    ordered.insert(
        "archived".to_owned(),
        json!({
            "type": "boolean",
            "description": "Return only archived sessions when true, otherwise only unarchived sessions. Defaults to false.",
        }),
    );
    for (key, value) in std::mem::take(object) {
        ordered.insert(key, value);
    }

    json!({
        "type": "object",
        "properties": Value::Object(ordered),
    })
}

/// Compiled canonical output schema of `list_workspace`.
pub fn workspace_output_schema() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "workspace_id": { "type": "string" },
                "title": { "type": "string" },
                "path": { "type": "string" },
                "created_at": {
                    "type": "string",
                    "description": "ISO 8601 creation time.",
                },
                "updated_at": {
                    "type": "string",
                    "description": "ISO 8601 update time.",
                },
            },
            "required": ["workspace_id", "title", "path", "created_at", "updated_at"],
        },
    })
}

/// Compiled canonical output schema of `list_session`.
pub fn session_output_schema() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "session_id": { "type": "string" },
                "title": { "oneOf": [{ "type": "string" }, { "type": "null" }] },
                "created_at": {
                    "type": "string",
                    "description": "ISO 8601 creation time.",
                },
                "updated_at": {
                    "type": "string",
                    "description": "ISO 8601 latest human prompt time, or creation time when unavailable.",
                },
            },
            "required": ["session_id", "title", "created_at", "updated_at"],
        },
    })
}

/// Validate raw JSON arguments against the compiled `list_workspace` parameter
/// schema. Returns violations in the same schema-walk order as the oracle.
pub fn validate_workspace_arguments(args: &Value) -> Vec<String> {
    validate_object_fields(
        args,
        &["limit", "offset"],
        &[ArgumentType::Integer, ArgumentType::Integer],
    )
}

/// Validate raw JSON arguments against the compiled `list_session` parameter
/// schema. Returns violations in the same schema-walk order as the oracle.
pub fn validate_session_arguments(args: &Value) -> Vec<String> {
    validate_object_fields(
        args,
        &["workspace_id", "archived", "limit", "offset"],
        &[
            ArgumentType::String,
            ArgumentType::Boolean,
            ArgumentType::Integer,
            ArgumentType::Integer,
        ],
    )
}

#[derive(Debug, Clone, Copy)]
enum ArgumentType {
    String,
    Boolean,
    Integer,
}

fn validate_object_fields(
    args: &Value,
    fields: &[&'static str],
    types: &[ArgumentType],
) -> Vec<String> {
    if !args.is_object() {
        return vec!["\"arguments\" must be an object".to_owned()];
    }
    let mut violations = Vec::new();
    for (field, expected) in fields.iter().zip(types.iter().copied()) {
        // serde_json cannot represent JavaScript `undefined`; every present
        // key, including null, is validated just like the oracle.
        let Some(value) = args.get(*field) else {
            continue;
        };
        let valid = match expected {
            ArgumentType::String => value.is_string(),
            ArgumentType::Boolean => value.is_boolean(),
            ArgumentType::Integer => is_json_integer(value),
        };
        if !valid {
            let expected_name = match expected {
                ArgumentType::String => "a string",
                ArgumentType::Boolean => "a boolean",
                ArgumentType::Integer => "an integer",
            };
            violations.push(format!("\"{field}\" must be {expected_name}"));
        }
    }
    violations
}

fn is_json_integer(value: &Value) -> bool {
    match value {
        Value::Number(number) => {
            if number.as_u64().is_some() || number.as_i64().is_some() {
                true
            } else {
                number.as_f64().is_some_and(|number| number.fract() == 0.0)
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::{
        session_output_schema, session_parameters_schema, validate_session_arguments,
        validate_workspace_arguments, workspace_output_schema, workspace_parameters_schema,
    };

    #[test]
    fn schemas_have_exact_model_visible_descriptions() {
        assert_eq!(
            workspace_parameters_schema()["properties"]["limit"]["description"],
            "Maximum entries to return, from 1 to 100. Defaults to 20."
        );
        assert_eq!(
            session_parameters_schema()["properties"]["archived"]["description"],
            "Return only archived sessions when true, otherwise only unarchived sessions. Defaults to false."
        );
        assert_eq!(
            session_output_schema()["items"]["required"],
            json!(["session_id", "title", "created_at", "updated_at"])
        );
        assert_eq!(
            workspace_output_schema()["items"]["properties"]["workspace_id"],
            json!({ "type": "string" })
        );
    }

    #[test]
    fn validation_is_soft_and_schema_ordered() {
        assert!(validate_workspace_arguments(&json!({})).is_empty());
        assert!(validate_workspace_arguments(&json!({"unknown": 1})).is_empty());
        assert_eq!(
            validate_workspace_arguments(&json!({"limit": 1.5, "offset": "x"})),
            [
                "\"limit\" must be an integer",
                "\"offset\" must be an integer"
            ]
        );
        assert_eq!(
            validate_session_arguments(&json!({"limit": 1.5, "workspace_id": 2, "archived": null})),
            [
                "\"workspace_id\" must be a string",
                "\"archived\" must be a boolean",
                "\"limit\" must be an integer",
            ]
        );
        assert_eq!(
            validate_workspace_arguments(&json!([])),
            ["\"arguments\" must be an object"]
        );
    }
}
