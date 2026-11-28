//! Unified author-facing JSON-value schema DSL and typed-tool construction.
//!
//! Rust accepts schema specifications as lossless `serde_json::Value` objects.
//! The compiler preserves the oracle's author-only vocabulary and projects to
//! the raw JSON Schema subset implemented by the adjacent core-tools unit.

use std::sync::Arc;

use dsh_prelude::serde_json::{Map, Value, json};

use super::super::u022a::json_schema::{
    JsonSchemaError, assert_supported_json_schema, validate_json_schema_value,
};
use super::contracts::{
    BoxFuture, ExecuteFn, HarnessError, IsConcurrencySafeFn, PresentCallFn, PresentResultFn,
    PresentationMetaFn, RenderFn, ToolDefinition, ToolOutputDefinition, ToolSchema,
    tool_args_error,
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
        let mut compiled = vec![Value::Null; branches.len()];
        for (index, branch) in branches.iter().enumerate() {
            compiled[index] =
                compile_value_schema_inner(branch, &format!("{path}.oneOf[{index}]"), false)?;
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
        if property_object.contains_key("required") {
            if property_object.get("required") != Some(&Value::Bool(true)) {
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

fn max_json_depth(value: &Value) -> usize {
    let mut deepest = 1;
    let mut stack = vec![(value, 1usize)];
    while let Some((current, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        match current {
            Value::Array(entries) => {
                stack.extend(entries.iter().map(|entry| (entry, depth + 1)));
            }
            Value::Object(entries) => {
                stack.extend(entries.values().map(|entry| (entry, depth + 1)));
            }
            _ => {}
        }
    }
    deepest
}

/// The oracle explicitly compiles 5,000-deep schemas without using the small
/// JavaScript call stack. Rust test threads also have small stacks, so deep
/// compilation runs the same recursive emitter on a bounded large-stack scoped
/// thread; shallow schemas stay on the caller thread.
fn with_schema_compile_stack<T, F>(depth: usize, operation: F) -> Result<T, JsonSchemaError>
where
    T: Send,
    F: FnOnce() -> Result<T, JsonSchemaError> + Send,
{
    if depth <= 512 {
        return operation();
    }
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("dsh-tools-schema-compiler".into())
            .stack_size(64 * 1024 * 1024)
            .spawn_scoped(scope, operation)
            .expect("schema compiler thread must spawn");
        handle
            .join()
            .expect("schema compiler thread must not panic")
    })
}

/// Compile one author-facing value schema to the enforced raw JSON Schema subset.
pub fn value_schema_spec_to_json_schema(spec: &Value) -> Result<Value, JsonSchemaError> {
    with_schema_compile_stack(max_json_depth(spec), || {
        let schema = compile_value_schema_inner(spec, "schema", false)?;
        assert_supported_json_schema(&schema)?;
        Ok(schema)
    })
}

fn parameter_schema_spec_to_json_schema_impl(spec: &Value) -> Result<Value, JsonSchemaError> {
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

/// Compile the implicit open parameter object into raw JSON Schema.
pub fn parameter_schema_spec_to_json_schema(spec: &Value) -> Result<Value, JsonSchemaError> {
    with_schema_compile_stack(max_json_depth(spec), || {
        parameter_schema_spec_to_json_schema_impl(spec)
    })
}

/// Validate model-generated arguments against an implicit parameter schema.
pub fn validate_args(spec: &Value, args: &Value) -> Result<Vec<String>, JsonSchemaError> {
    with_schema_compile_stack(max_json_depth(spec).max(max_json_depth(args)), || {
        let schema = parameter_schema_spec_to_json_schema_impl(spec)?;
        Ok(validate_json_schema_value(&schema, args, ""))
    })
}

/// Options for [`define_tool`]. Rust closures are explicit `Arc` values because
/// type-level TypeScript inference has no runtime representation.
pub struct DefineToolOptions {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub output_schema: Value,
    pub render: Arc<RenderFn>,
    pub presentation_meta: Option<Arc<PresentationMetaFn>>,
    pub defer_loading: Option<bool>,
    pub timeout_ms: Option<f64>,
    pub is_concurrency_safe: Option<Arc<IsConcurrencySafeFn>>,
    pub execute: Arc<ExecuteFn>,
    pub project_content: Option<Arc<super::contracts::ProjectContentFn>>,
    pub finalize_content: Option<Arc<super::contracts::FinalizeContentFn>>,
    pub present_call: Option<Arc<PresentCallFn>>,
    pub present_result: Option<Arc<PresentResultFn>>,
}

fn schema_error_as_harness(error: JsonSchemaError) -> HarnessError {
    HarnessError {
        message: error.to_string(),
        code: Some("UNSUPPORTED_SCHEMA".into()),
        name: Some("JsonSchemaError".into()),
        reason: None,
    }
}

/// Define a first-party tool with strict execution validation and soft replay
/// validation for presenters and concurrency classification.
pub fn define_tool(options: DefineToolOptions) -> Result<ToolDefinition, HarnessError> {
    if let Some(timeout_ms) = options.timeout_ms
        && (!timeout_ms.is_finite() || timeout_ms <= 0.0)
    {
        return Err(HarnessError::type_error(format!(
            "defineTool({}): timeoutMs must be a positive finite number",
            options.name
        )));
    }
    let parameters_json = parameter_schema_spec_to_json_schema(&options.parameters)
        .map_err(schema_error_as_harness)?;
    let parameters = parameters_json
        .as_object()
        .expect("compiled parameter schema is an object")
        .clone();
    let output_schema = value_schema_spec_to_json_schema(&options.output_schema)
        .map_err(schema_error_as_harness)?;

    let validation_schema = parameters_json.clone();
    let user_execute = options.execute.clone();
    let execute: Arc<ExecuteFn> = Arc::new(
        move |args, exec| -> BoxFuture<'static, Result<Value, HarnessError>> {
            let validation_schema = validation_schema.clone();
            let user_execute = user_execute.clone();
            Box::pin(async move {
                let violations = validate_json_schema_value(&validation_schema, &args, "");
                if !violations.is_empty() {
                    return Err(tool_args_error(&violations));
                }
                user_execute(args, exec).await
            })
        },
    );

    let validation_schema = parameters_json.clone();
    let is_concurrency_safe = options.is_concurrency_safe.map(|user| {
        Arc::new(move |args: &Value| {
            if !validate_json_schema_value(&validation_schema, args, "").is_empty() {
                return false;
            }
            user(args)
        }) as Arc<IsConcurrencySafeFn>
    });

    let validation_schema = parameters_json.clone();
    let present_call = options.present_call.map(|user| {
        Arc::new(move |args: &Value| {
            if !validate_json_schema_value(&validation_schema, args, "").is_empty() {
                return None;
            }
            user(args)
        }) as Arc<PresentCallFn>
    });

    let validation_schema = parameters_json.clone();
    let present_result = options.present_result.map(|user| {
        Arc::new(move |args: &Value, result: &super::contracts::ToolResult| {
            if !validate_json_schema_value(&validation_schema, args, "").is_empty() {
                return None;
            }
            user(args, result)
        }) as Arc<PresentResultFn>
    });

    Ok(ToolDefinition {
        name: options.name,
        description: options.description,
        parameters,
        defer_loading: options.defer_loading.filter(|enabled| *enabled),
        timeout_ms: options.timeout_ms,
        output: ToolOutputDefinition {
            schema: output_schema,
            render: options.render,
            presentation_meta: options.presentation_meta,
        },
        execute,
        project_content: options.project_content,
        finalize_content: options.finalize_content,
        is_concurrency_safe,
        present_call,
        present_result,
    })
}

/// Omit execution and presentation callbacks from a tool definition.
pub fn project_tool_schema(definition: &ToolDefinition, detach_parameters: bool) -> ToolSchema {
    let mut projected = definition.schema();
    if detach_parameters {
        projected.parameters = projected.parameters.clone();
    }
    projected
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn compiles_value_roots_and_parameter_openness() {
        assert_eq!(
            value_schema_spec_to_json_schema(&json!({
                "type": "array",
                "items": { "type": "json" }
            }))
            .unwrap(),
            json!({ "type": "array", "items": {} })
        );
        let schema = parameter_schema_spec_to_json_schema(&json!({
            "closed": {
                "type": "object",
                "additionalProperties": false,
                "required": true,
                "properties": { "id": { "type": "integer", "required": true } }
            },
            "open": { "type": "object", "additionalProperties": true }
        }))
        .unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["closed"]));
        assert_eq!(schema["properties"]["closed"]["required"], json!(["id"]));
        assert!(
            !schema
                .as_object()
                .unwrap()
                .contains_key("additionalProperties")
        );
    }

    #[test]
    fn rejects_invalid_author_forms() {
        for spec in [
            json!({ "type": "object" }),
            json!({ "oneOf": [{ "type": "string" }] }),
            json!({ "type": "number", "enum": ["1"] }),
            json!({ "type": "string", "enum": ["a"], "const": "b" }),
            json!({ "type": "integer", "const": 1.5 }),
            json!({ "type": "array", "items": { "type": "string", "required": true } }),
            json!({ "type": "array", "items": 42 }),
            json!({ "type": "string", "extra": true }),
            json!({ "type": "string", "oneOf": [{ "type": "string" }, { "type": "null" }] }),
            json!({ "oneOf": "not-an-array" }),
            json!({ "type": "string", "enum": "a" }),
            json!({}),
            Value::Null,
        ] {
            assert!(
                value_schema_spec_to_json_schema(&spec).is_err(),
                "expected rejection: {spec}"
            );
        }
        assert!(
            parameter_schema_spec_to_json_schema(&json!({
                "value": { "type": "string", "required": false }
            }))
            .is_err()
        );
    }

    #[test]
    fn validation_reports_oracle_paths() {
        let spec = json!({
            "path": { "type": "string", "required": true },
            "line": { "type": "integer" }
        });
        assert_eq!(
            validate_args(&spec, &json!({})).unwrap(),
            vec!["missing required property \"path\""]
        );
        assert_eq!(
            validate_args(&spec, &json!({ "path": "x", "line": 1.5 })).unwrap(),
            vec!["\"line\" must be an integer"]
        );
    }

    #[test]
    fn compiles_oracle_depth_unions_without_caller_stack_recursion() {
        let depth = 5_000;
        let mut spec = json!({ "type": "string" });
        for _ in 0..depth {
            spec = json!({ "oneOf": [spec, { "type": "null" }] });
        }

        let compiled = value_schema_spec_to_json_schema(&spec).unwrap();
        let mut cursor = &compiled;
        let mut layers = 0usize;
        while let Some(branches) = cursor.get("oneOf").and_then(Value::as_array) {
            cursor = &branches[0];
            layers += 1;
        }
        assert_eq!(layers, depth);
        assert_eq!(cursor, &json!({ "type": "string" }));
    }
}
