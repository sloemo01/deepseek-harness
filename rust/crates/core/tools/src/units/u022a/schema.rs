//! Author-facing tool schema DSL and model-schema projection.
//!
//! Rust represents schema specs as lossless `serde_json::Value` objects. The
//! compiler enforces the same author-only vocabulary as
//! `packages/core/tools/src/schema.ts` before producing the enforced raw JSON
//! Schema subset implemented in [`super::json_schema`].

use std::fmt;

use dsh_prelude::serde_json::{Map, Value, json};

use super::ToolSchema;
use super::json_schema::{
    JsonSchemaError, assert_supported_json_schema, validate_json_schema_value,
};

const ANNOTATION_KEYS: &[&str] = &["description", "title", "default", "examples"];

fn author_error(message: String) -> JsonSchemaError {
    JsonSchemaError::new(vec![message])
}

fn assert_author_keys(
    source: &Map<String, Value>,
    path: &str,
    allowed: &[&str],
) -> Result<(), JsonSchemaError> {
    for key in source.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(author_error(format!(
                "{path}.{key} is not supported by the value schema DSL"
            )));
        }
    }
    Ok(())
}

fn copy_annotations(source: &Map<String, Value>, target: &mut Map<String, Value>) {
    for key in ANNOTATION_KEYS {
        if let Some(value) = source.get(*key) {
            target.insert((*key).to_owned(), value.clone());
        }
    }
}

fn compile_value_schema_inner(
    input: &Value,
    path: &str,
    allow_required: bool,
) -> Result<Value, JsonSchemaError> {
    let Some(source) = input.as_object() else {
        return Err(author_error(format!(
            "{path} must be a value schema object"
        )));
    };
    let mut allowed: Vec<&str> = ANNOTATION_KEYS.to_vec();
    if allow_required {
        allowed.push("required");
    }

    let mut node = Map::new();
    if source.contains_key("oneOf") {
        allowed.extend(["oneOf", "type"]);
        assert_author_keys(source, path, &allowed)?;
        if source.contains_key("type") {
            return Err(author_error(format!(
                "{path} cannot declare both type and oneOf"
            )));
        }
        let Some(branches) = source.get("oneOf").and_then(Value::as_array) else {
            return Err(author_error(format!(
                "{path}.oneOf must be an array of at least two value schemas"
            )));
        };
        if branches.len() < 2 {
            return Err(author_error(format!(
                "{path}.oneOf must be an array of at least two value schemas"
            )));
        }
        copy_annotations(source, &mut node);
        let mut compiled = Vec::with_capacity(branches.len());
        for (index, branch) in branches.iter().enumerate() {
            compiled.push(compile_value_schema_inner(
                branch,
                &format!("{path}.oneOf[{index}]"),
                false,
            )?);
        }
        node.insert("oneOf".into(), Value::Array(compiled));
        return Ok(Value::Object(node));
    }

    let input_type = source.get("type").and_then(Value::as_str);
    match input_type {
        Some("json") => {
            allowed.push("type");
            assert_author_keys(source, path, &allowed)?;
            copy_annotations(source, &mut node);
        }
        Some("object") => {
            allowed.extend(["type", "properties", "additionalProperties"]);
            assert_author_keys(source, path, &allowed)?;
            let Some(additional) = source.get("additionalProperties").and_then(Value::as_bool)
            else {
                return Err(author_error(format!(
                    "{path}.additionalProperties must be explicitly true or false"
                )));
            };
            node.insert("type".into(), json!("object"));
            copy_annotations(source, &mut node);
            node.insert("additionalProperties".into(), json!(additional));
            if let Some(properties) = source.get("properties") {
                let compiled =
                    compile_property_map_inner(properties, &format!("{path}.properties"))?;
                node.insert("properties".into(), compiled.properties);
                if let Some(required) = compiled.required {
                    node.insert(
                        "required".into(),
                        Value::Array(required.into_iter().map(Value::String).collect()),
                    );
                }
            }
        }
        Some("array") => {
            allowed.extend(["type", "items"]);
            assert_author_keys(source, path, &allowed)?;
            node.insert("type".into(), json!("array"));
            copy_annotations(source, &mut node);
            if let Some(items) = source.get("items") {
                node.insert(
                    "items".into(),
                    compile_value_schema_inner(items, &format!("{path}.items"), false)?,
                );
            }
        }
        Some(kind @ ("string" | "number" | "integer" | "boolean" | "null")) => {
            allowed.extend(["type", "enum", "const"]);
            assert_author_keys(source, path, &allowed)?;
            node.insert("type".into(), json!(kind));
            copy_annotations(source, &mut node);
            if let Some(entries) = source.get("enum") {
                if !entries.is_array() {
                    return Err(author_error(format!(
                        "{path}.enum must be a non-empty array of scalar values"
                    )));
                }
                node.insert("enum".into(), entries.clone());
            }
            if let Some(constant) = source.get("const") {
                node.insert("const".into(), constant.clone());
            }
        }
        _ => {
            return Err(author_error(format!(
                "{path}.type must be string/number/integer/boolean/null/array/object/json, or use oneOf"
            )));
        }
    }
    Ok(Value::Object(node))
}

struct CompiledPropertyMap {
    properties: Value,
    required: Option<Vec<String>>,
}

fn compile_property_map_inner(
    input: &Value,
    path: &str,
) -> Result<CompiledPropertyMap, JsonSchemaError> {
    let Some(source) = input.as_object() else {
        return Err(author_error(format!(
            "{path} must be an object of value schemas"
        )));
    };
    let mut properties = Map::new();
    let mut required = Vec::new();
    for (key, property) in source {
        let Some(property_object) = property.as_object() else {
            return Err(author_error(format!(
                "{path}.{key} must be a value schema object"
            )));
        };
        if let Some(req) = property_object.get("required") {
            if req != &Value::Bool(true) {
                return Err(author_error(format!(
                    "{path}.{key}.required must be true when present"
                )));
            }
            required.push(key.clone());
        }
        properties.insert(
            key.clone(),
            compile_value_schema_inner(property, &format!("{path}.{key}"), true)?,
        );
    }
    Ok(CompiledPropertyMap {
        properties: Value::Object(properties),
        required: (!required.is_empty()).then_some(required),
    })
}

/// Compile one author-facing value schema to the enforced raw JSON Schema subset.
pub fn value_schema_spec_to_json_schema(spec: &Value) -> Result<Value, JsonSchemaError> {
    let schema = compile_value_schema_inner(spec, "schema", false)?;
    assert_supported_json_schema(&schema)?;
    Ok(schema)
}

/// Compile the implicit open parameter object into raw JSON Schema.
pub fn parameter_schema_spec_to_json_schema(spec: &Value) -> Result<Value, JsonSchemaError> {
    let compiled = compile_property_map_inner(spec, "parameters")?;
    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), compiled.properties);
    if let Some(required) = compiled.required {
        schema.insert(
            "required".into(),
            Value::Array(required.into_iter().map(Value::String).collect()),
        );
    }
    let schema = Value::Object(schema);
    assert_supported_json_schema(&schema)?;
    Ok(schema)
}

/// Invalid model-generated arguments for a typed tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError {
    pub violations: Vec<String>,
}

impl fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid arguments: {}", self.violations.join("; "))
    }
}

impl std::error::Error for ToolArgsError {}

/// Validate model-generated arguments against an implicit parameter schema.
pub fn validate_args(spec: &Value, args: &Value) -> Result<Vec<String>, JsonSchemaError> {
    let schema = parameter_schema_spec_to_json_schema(spec)?;
    Ok(validate_json_schema_value(&schema, args, ""))
}

/// Validate or return the shared typed-tool argument error.
pub fn validate_args_or_error(spec: &Value, args: &Value) -> Result<(), ToolArgsError> {
    let violations = validate_args(spec, args).map_err(|err| ToolArgsError {
        violations: err.violations,
    })?;
    if violations.is_empty() {
        Ok(())
    } else {
        Err(ToolArgsError { violations })
    }
}

/// Omit execution and presentation callbacks from a tool definition. Values in
/// Rust are immutable snapshots already, so `detach_parameters` is retained as
/// an explicit compatibility switch even though both modes clone the same
/// lossless value.
pub fn project_tool_schema(definition: &ToolSchema, detach_parameters: bool) -> ToolSchema {
    let mut projected = definition.clone();
    if detach_parameters {
        projected.parameters = projected.parameters.clone();
    }
    projected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_parameter_schema_with_per_property_requiredness() {
        let schema = parameter_schema_spec_to_json_schema(&json!({
            "path": { "type": "string", "required": true, "description": "File path" },
            "line": { "type": "integer" },
            "mode": { "oneOf": [{ "type": "string", "const": "read" }, { "type": "null" }] }
        }))
        .unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["path"]));
        assert_eq!(schema["properties"]["path"]["type"], "string");
        assert!(
            !schema
                .as_object()
                .unwrap()
                .contains_key("additionalProperties")
        );

        assert!(
            validate_args(
                &json!({ "path": { "type": "string", "required": true } }),
                &json!({ "path": "x", "extra": 1 })
            )
            .unwrap()
            .is_empty()
        );
        let violations = validate_args(
            &json!({ "path": { "type": "string", "required": true } }),
            &json!({}),
        )
        .unwrap();
        assert_eq!(violations, vec!["missing required property \"path\""]);
    }

    #[test]
    fn rejects_author_only_misuse() {
        let err = parameter_schema_spec_to_json_schema(&json!({
            "x": { "type": "object" }
        }))
        .unwrap_err();
        assert!(
            err.violations[0].contains("additionalProperties must be explicitly true or false")
        );
    }
}
