//! Unified author-facing JSON-value schema DSL and typed-tool construction.
//!
//! Rust accepts schema specifications as lossless `serde_json::Value` objects.
//! The compiler preserves the oracle's author-only vocabulary and projects to
//! the raw JSON Schema subset implemented by the adjacent core-tools unit.

use std::fmt;
use std::rc::Rc;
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
    path: &dyn fmt::Display,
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

struct CompiledPropertyMap {
    properties: Value,
    required: Option<Vec<String>>,
}

enum CompileOutput {
    Value(Value),
    Properties(CompiledPropertyMap),
}

#[derive(Clone)]
struct CompilePath {
    node: Rc<CompilePathNode>,
}

struct CompilePathNode {
    parent: Option<Rc<CompilePathNode>>,
    segment: String,
}

impl CompilePath {
    fn root(path: &str) -> Self {
        Self {
            node: Rc::new(CompilePathNode {
                parent: None,
                segment: path.to_owned(),
            }),
        }
    }

    fn child(&self, segment: String) -> Self {
        Self {
            node: Rc::new(CompilePathNode {
                parent: Some(self.node.clone()),
                segment,
            }),
        }
    }
}

impl fmt::Display for CompilePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut segments = Vec::new();
        let mut current = Some(&self.node);
        while let Some(node) = current {
            segments.push(node.segment.as_str());
            current = node.parent.as_ref();
        }
        for segment in segments.iter().rev() {
            f.write_str(segment)?;
        }
        Ok(())
    }
}

struct PropertyMapState<'a> {
    entries: Vec<(&'a String, &'a Value)>,
    path: CompilePath,
    index: usize,
    required: Vec<String>,
    properties: Map<String, Value>,
}

enum CompileTask<'a> {
    Value {
        input: &'a Value,
        path: CompilePath,
        allow_required: bool,
    },
    PropertyMap {
        input: &'a Value,
        path: CompilePath,
    },
    PropertyMapStep(PropertyMapState<'a>),
    ResumePropertyMap {
        state: PropertyMapState<'a>,
        key: String,
    },
    AssembleOneOf {
        source: &'a Map<String, Value>,
        branch_count: usize,
    },
    AssembleObject {
        source: &'a Map<String, Value>,
        additional: bool,
        has_properties: bool,
    },
    AssembleArray {
        source: &'a Map<String, Value>,
        has_items: bool,
    },
}

fn pop_value_output(outputs: &mut Vec<CompileOutput>) -> Value {
    match outputs.pop().expect("compiled value output missing") {
        CompileOutput::Value(value) => value,
        CompileOutput::Properties(_) => panic!("compiled property map used as a value schema"),
    }
}

fn pop_properties_output(outputs: &mut Vec<CompileOutput>) -> CompiledPropertyMap {
    match outputs.pop().expect("compiled properties output missing") {
        CompileOutput::Properties(properties) => properties,
        CompileOutput::Value(_) => panic!("compiled value used as a property map"),
    }
}

fn compile_leaf_schema(
    source: &Map<String, Value>,
    path: &CompilePath,
    kind: &str,
) -> Result<Value, JsonSchemaError> {
    let mut node = Map::new();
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
    Ok(Value::Object(node))
}

fn process_compile_task<'a>(
    task: CompileTask<'a>,
    tasks: &mut Vec<CompileTask<'a>>,
    outputs: &mut Vec<CompileOutput>,
) -> Result<(), JsonSchemaError> {
    match task {
        CompileTask::Value {
            input,
            path,
            allow_required,
        } => {
            let Some(source) = input.as_object() else {
                return Err(author_error(format!(
                    "{path} must be a value schema object"
                )));
            };
            let mut allowed: Vec<&str> = ANNOTATION_KEYS.to_vec();
            if allow_required {
                allowed.push("required");
            }

            if source.contains_key("oneOf") {
                allowed.extend(["oneOf", "type"]);
                assert_author_keys(source, &path, &allowed)?;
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
                tasks.push(CompileTask::AssembleOneOf {
                    source,
                    branch_count: branches.len(),
                });
                for (index, branch) in branches.iter().enumerate().rev() {
                    tasks.push(CompileTask::Value {
                        input: branch,
                        path: path.child(format!(".oneOf[{index}]")),
                        allow_required: false,
                    });
                }
                return Ok(());
            }

            match source.get("type").and_then(Value::as_str) {
                Some("json") => {
                    allowed.push("type");
                    assert_author_keys(source, &path, &allowed)?;
                    let mut node = Map::new();
                    copy_annotations(source, &mut node);
                    outputs.push(CompileOutput::Value(Value::Object(node)));
                }
                Some("object") => {
                    allowed.extend(["type", "properties", "additionalProperties"]);
                    assert_author_keys(source, &path, &allowed)?;
                    let Some(additional) =
                        source.get("additionalProperties").and_then(Value::as_bool)
                    else {
                        return Err(author_error(format!(
                            "{path}.additionalProperties must be explicitly true or false"
                        )));
                    };
                    let properties = source.get("properties");
                    tasks.push(CompileTask::AssembleObject {
                        source,
                        additional,
                        has_properties: properties.is_some(),
                    });
                    if let Some(properties) = properties {
                        tasks.push(CompileTask::PropertyMap {
                            input: properties,
                            path: path.child(".properties".into()),
                        });
                    }
                }
                Some("array") => {
                    allowed.extend(["type", "items"]);
                    assert_author_keys(source, &path, &allowed)?;
                    let items = source.get("items");
                    tasks.push(CompileTask::AssembleArray {
                        source,
                        has_items: items.is_some(),
                    });
                    if let Some(items) = items {
                        tasks.push(CompileTask::Value {
                            input: items,
                            path: path.child(".items".into()),
                            allow_required: false,
                        });
                    }
                }
                Some(kind @ ("string" | "number" | "integer" | "boolean" | "null")) => {
                    allowed.extend(["type", "enum", "const"]);
                    assert_author_keys(source, &path, &allowed)?;
                    outputs.push(CompileOutput::Value(compile_leaf_schema(
                        source, &path, kind,
                    )?));
                }
                _ => {
                    return Err(author_error(format!(
                        "{path}.type must be string/number/integer/boolean/null/array/object/json, or use oneOf"
                    )));
                }
            }
        }
        CompileTask::PropertyMap { input, path } => {
            let Some(source) = input.as_object() else {
                return Err(author_error(format!(
                    "{path} must be an object of value schemas"
                )));
            };
            tasks.push(CompileTask::PropertyMapStep(PropertyMapState {
                entries: source.iter().collect(),
                path,
                index: 0,
                required: Vec::new(),
                properties: Map::new(),
            }));
        }
        CompileTask::PropertyMapStep(mut state) => {
            if state.index == state.entries.len() {
                outputs.push(CompileOutput::Properties(CompiledPropertyMap {
                    properties: Value::Object(state.properties),
                    required: (!state.required.is_empty()).then_some(state.required),
                }));
                return Ok(());
            }
            let (key, property) = state.entries[state.index];
            let property_path = state.path.child(format!(".{key}"));
            let Some(property_object) = property.as_object() else {
                let partial = std::mem::take(&mut state.properties);
                super::super::u022a::json_schema::drop_json_value_iteratively(Value::Object(
                    partial,
                ));
                return Err(author_error(format!(
                    "{property_path} must be a value schema object"
                )));
            };
            if property_object.contains_key("required") {
                if property_object.get("required") != Some(&Value::Bool(true)) {
                    let partial = std::mem::take(&mut state.properties);
                    super::super::u022a::json_schema::drop_json_value_iteratively(Value::Object(
                        partial,
                    ));
                    return Err(author_error(format!(
                        "{property_path}.required must be true when present"
                    )));
                }
                state.required.push(key.clone());
            }
            state.index += 1;
            tasks.push(CompileTask::ResumePropertyMap {
                state,
                key: key.clone(),
            });
            tasks.push(CompileTask::Value {
                input: property,
                path: property_path,
                allow_required: true,
            });
        }
        CompileTask::ResumePropertyMap { mut state, key } => {
            let compiled = pop_value_output(outputs);
            state.properties.insert(key, compiled);
            tasks.push(CompileTask::PropertyMapStep(state));
        }
        CompileTask::AssembleOneOf {
            source,
            branch_count,
        } => {
            let mut branches = Vec::with_capacity(branch_count);
            for _ in 0..branch_count {
                branches.push(pop_value_output(outputs));
            }
            branches.reverse();
            let mut node = Map::new();
            copy_annotations(source, &mut node);
            node.insert("oneOf".into(), Value::Array(branches));
            outputs.push(CompileOutput::Value(Value::Object(node)));
        }
        CompileTask::AssembleObject {
            source,
            additional,
            has_properties,
        } => {
            let compiled = has_properties.then(|| pop_properties_output(outputs));
            let mut node = Map::new();
            node.insert("type".into(), json!("object"));
            copy_annotations(source, &mut node);
            node.insert("additionalProperties".into(), json!(additional));
            if let Some(compiled) = compiled {
                node.insert("properties".into(), compiled.properties);
                if let Some(required) = compiled.required {
                    node.insert(
                        "required".into(),
                        Value::Array(required.into_iter().map(Value::String).collect()),
                    );
                }
            }
            outputs.push(CompileOutput::Value(Value::Object(node)));
        }
        CompileTask::AssembleArray { source, has_items } => {
            let items = has_items.then(|| pop_value_output(outputs));
            let mut node = Map::new();
            node.insert("type".into(), json!("array"));
            copy_annotations(source, &mut node);
            if let Some(items) = items {
                node.insert("items".into(), items);
            }
            outputs.push(CompileOutput::Value(Value::Object(node)));
        }
    }
    Ok(())
}

fn drop_compile_output(output: CompileOutput) {
    match output {
        CompileOutput::Value(value) => {
            super::super::u022a::json_schema::drop_json_value_iteratively(value);
        }
        CompileOutput::Properties(properties) => {
            super::super::u022a::json_schema::drop_json_value_iteratively(properties.properties);
        }
    }
}

fn drop_compile_task(task: CompileTask<'_>) {
    match task {
        CompileTask::PropertyMapStep(state) | CompileTask::ResumePropertyMap { state, .. } => {
            super::super::u022a::json_schema::drop_json_value_iteratively(Value::Object(
                state.properties,
            ));
        }
        _ => {}
    }
}

fn run_compile_tasks(initial: CompileTask<'_>) -> Result<CompileOutput, JsonSchemaError> {
    let mut tasks = vec![initial];
    let mut outputs = Vec::new();
    while let Some(task) = tasks.pop() {
        if let Err(error) = process_compile_task(task, &mut tasks, &mut outputs) {
            for output in outputs {
                drop_compile_output(output);
            }
            for task in tasks {
                drop_compile_task(task);
            }
            return Err(error);
        }
    }
    debug_assert_eq!(outputs.len(), 1);
    Ok(outputs.pop().expect("compile output missing"))
}

fn compile_value_schema_inner(
    input: &Value,
    path: &str,
    allow_required: bool,
) -> Result<Value, JsonSchemaError> {
    match run_compile_tasks(CompileTask::Value {
        input,
        path: CompilePath::root(path),
        allow_required,
    })? {
        CompileOutput::Value(value) => Ok(value),
        CompileOutput::Properties(_) => unreachable!("value compilation cannot produce properties"),
    }
}

fn compile_property_map_inner(
    input: &Value,
    path: &str,
) -> Result<CompiledPropertyMap, JsonSchemaError> {
    match run_compile_tasks(CompileTask::PropertyMap {
        input,
        path: CompilePath::root(path),
    })? {
        CompileOutput::Properties(properties) => Ok(properties),
        CompileOutput::Value(_) => unreachable!("property compilation cannot produce a value"),
    }
}

/// Compile one author-facing value schema to the enforced raw JSON Schema subset.
pub fn value_schema_spec_to_json_schema(spec: &Value) -> Result<Value, JsonSchemaError> {
    let schema = compile_value_schema_inner(spec, "schema", false)?;
    assert_supported_json_schema(&schema)?;
    Ok(schema)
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
    parameter_schema_spec_to_json_schema_impl(spec)
}

/// Validate model-generated arguments against an implicit parameter schema.
pub fn validate_args(spec: &Value, args: &Value) -> Result<Vec<String>, JsonSchemaError> {
    let schema = parameter_schema_spec_to_json_schema_impl(spec)?;
    Ok(validate_json_schema_value(&schema, args, ""))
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
            let inner = std::mem::replace(&mut spec, Value::Null);
            let mut node = Map::new();
            node.insert(
                "oneOf".into(),
                Value::Array(vec![inner, json!({ "type": "null" })]),
            );
            spec = Value::Object(node);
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
        super::super::super::u022a::json_schema::drop_json_value_iteratively(compiled);
        super::super::super::u022a::json_schema::drop_json_value_iteratively(spec);
    }
}
