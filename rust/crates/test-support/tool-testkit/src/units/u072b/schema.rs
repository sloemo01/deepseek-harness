//! Author-facing tool schema DSL compilation and enforced-subset validation.
//!
//! This is the Rust value-level counterpart of the schema behavior consumed by
//! `defineContentToolFixture`. TypeScript's compile-time inference has no Rust
//! equivalent; the runtime schema syntax, diagnostics, and validation order are
//! preserved instead.

use std::fmt;

use dsh_prelude::serde_json::{Map, Value, json};

/// Schema compilation or raw-schema assertion failure.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaError {
    /// Individual path-qualified violations in walk order.
    pub violations: Vec<String>,
}

impl SchemaError {
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }

    fn one(message: impl Into<String>) -> Self {
        Self::new(vec![message.into()])
    }

    /// TypeScript `JsonSchemaError` message text.
    pub fn message(&self) -> String {
        format!("unsupported JSON schema: {}", self.violations.join("; "))
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for SchemaError {}

const ANNOTATION_KEYS: [&str; 4] = ["description", "title", "default", "examples"];
const SCALAR_TYPES: [&str; 5] = ["string", "number", "integer", "boolean", "null"];

fn author_error(message: impl Into<String>) -> SchemaError {
    SchemaError::one(message)
}

fn object<'a>(
    value: &'a Value,
    path: &str,
    what: &str,
) -> Result<&'a Map<String, Value>, SchemaError> {
    value
        .as_object()
        .ok_or_else(|| author_error(format!("{path} must be {what}")))
}

fn copy_annotations(source: &Map<String, Value>, target: &mut Map<String, Value>) {
    for key in ANNOTATION_KEYS {
        if let Some(value) = source.get(key) {
            target.insert(key.to_owned(), value.clone());
        }
    }
}

fn assert_author_keys(
    source: &Map<String, Value>,
    path: &str,
    allowed: &[&str],
) -> Result<(), SchemaError> {
    for key in source.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(author_error(format!(
                "{path}.{key} is not supported by the value schema DSL"
            )));
        }
    }
    Ok(())
}

fn compile_property_map(
    input: &Value,
    path: &str,
) -> Result<(Map<String, Value>, Vec<String>), SchemaError> {
    let source = object(input, path, "an object of value schemas")?;
    let mut properties = Map::new();
    let mut required = Vec::new();
    for (key, property) in source {
        let child_path = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        let property_object = object(property, &child_path, "a value schema object")?;
        if let Some(required_flag) = property_object.get("required") {
            if required_flag != &Value::Bool(true) {
                return Err(author_error(format!(
                    "{child_path}.required must be true when present"
                )));
            }
            required.push(key.clone());
        }
        properties.insert(
            key.clone(),
            compile_value_schema_at(property, &child_path, true)?,
        );
    }
    Ok((properties, required))
}

fn compile_value_schema_at(
    input: &Value,
    path: &str,
    allow_required: bool,
) -> Result<Value, SchemaError> {
    let source = object(input, path, "a value schema object")?;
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
        let branches = source
            .get("oneOf")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                author_error(format!(
                    "{path}.oneOf must be an array of at least two value schemas"
                ))
            })?;
        if branches.len() < 2 {
            return Err(author_error(format!(
                "{path}.oneOf must be an array of at least two value schemas"
            )));
        }
        copy_annotations(source, &mut node);
        let mut compiled = Vec::with_capacity(branches.len());
        for (index, branch) in branches.iter().enumerate() {
            compiled.push(compile_value_schema_at(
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
            let additional = source.get("additionalProperties").and_then(Value::as_bool);
            let Some(additional) = additional else {
                return Err(author_error(format!(
                    "{path}.additionalProperties must be explicitly true or false"
                )));
            };
            node.insert("type".into(), json!("object"));
            copy_annotations(source, &mut node);
            node.insert("additionalProperties".into(), Value::Bool(additional));
            if let Some(properties_input) = source.get("properties") {
                let (properties, required) =
                    compile_property_map(properties_input, &format!("{path}.properties"))?;
                node.insert("properties".into(), Value::Object(properties));
                if !required.is_empty() {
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
                    compile_value_schema_at(items, &format!("{path}.items"), false)?,
                );
            }
        }
        Some(kind @ ("string" | "number" | "integer" | "boolean" | "null")) => {
            allowed.extend(["type", "enum", "const"]);
            assert_author_keys(source, path, &allowed)?;
            node.insert("type".into(), json!(kind));
            copy_annotations(source, &mut node);
            if let Some(enum_values) = source.get("enum") {
                if !enum_values.is_array() {
                    return Err(author_error(format!(
                        "{path}.enum must be a non-empty array of scalar values"
                    )));
                }
                node.insert("enum".into(), enum_values.clone());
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

fn scalar_matches(kind: &str, value: &Value) -> bool {
    match kind {
        "string" => value.is_string(),
        "number" => is_json_number(value),
        "integer" => is_json_integer(value),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn is_negative_zero(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|number| number == 0.0 && number.is_sign_negative())
}

fn is_json_number(value: &Value) -> bool {
    value.is_number() && !is_negative_zero(value)
}

fn is_json_integer(value: &Value) -> bool {
    if !is_json_number(value) {
        return false;
    }
    if value.as_i64().is_some() || value.as_u64().is_some() {
        return true;
    }
    value
        .as_f64()
        .is_some_and(|number| number.is_finite() && number.fract() == 0.0)
}

/// Assert the enforced raw JSON Schema subset used by tool input/output contracts.
pub fn assert_supported_json_schema(schema: &Value) -> Result<(), SchemaError> {
    fn check(node: &Value, path: &str, violations: &mut Vec<String>) {
        let Some(object) = node.as_object() else {
            violations.push(format!("{path} must be a schema object"));
            return;
        };
        for key in object.keys() {
            let supported = matches!(
                key.as_str(),
                "type"
                    | "oneOf"
                    | "properties"
                    | "required"
                    | "additionalProperties"
                    | "items"
                    | "enum"
                    | "const"
                    | "description"
                    | "title"
                    | "default"
                    | "examples"
            );
            if !supported {
                violations.push(format!(
                    "{path}.{key} is not a supported keyword (subset: type/oneOf/properties/required/additionalProperties/items/enum/const + annotations)"
                ));
            }
        }
        if object.contains_key("description") && !object["description"].is_string() {
            violations.push(format!("{path}.description must be a string"));
        }
        if object.contains_key("title") && !object["title"].is_string() {
            violations.push(format!("{path}.title must be a string"));
        }
        let has_type = object.contains_key("type");
        let has_one_of = object.contains_key("oneOf");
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
                if object.contains_key(key) {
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
                if object.contains_key(key) {
                    violations.push(format!("{path}.{key} is not supported beside oneOf"));
                }
            }
            match object.get("oneOf").and_then(Value::as_array) {
                Some(branches) if branches.len() >= 2 => {
                    for (index, branch) in branches.iter().enumerate() {
                        check(branch, &format!("{path}.oneOf[{index}]"), violations);
                    }
                }
                _ => violations.push(format!(
                    "{path}.oneOf must be an array of at least two schemas"
                )),
            }
            return;
        }
        let Some(kind) = object.get("type").and_then(Value::as_str) else {
            violations.push(format!(
                "{path}.type must be one of object/array/string/number/integer/boolean/null"
            ));
            return;
        };
        if !matches!(
            kind,
            "object" | "array" | "string" | "number" | "integer" | "boolean" | "null"
        ) {
            violations.push(format!(
                "{path}.type must be one of object/array/string/number/integer/boolean/null"
            ));
            return;
        }
        for (key, kinds) in [
            ("properties", vec!["object"]),
            ("required", vec!["object"]),
            ("additionalProperties", vec!["object"]),
            ("items", vec!["array"]),
            ("enum", SCALAR_TYPES.to_vec()),
            ("const", SCALAR_TYPES.to_vec()),
        ] {
            if object.contains_key(key) && !kinds.contains(&kind) {
                violations.push(format!("{path}.{key} is not supported on type \"{kind}\""));
            }
        }
        match kind {
            "object" => {
                if let Some(properties) = object.get("properties") {
                    if let Some(properties) = properties.as_object() {
                        for (key, child) in properties {
                            check(child, &format!("{path}.properties.{key}"), violations);
                        }
                    } else {
                        violations.push(format!("{path}.properties must be an object of schemas"));
                    }
                }
                if let Some(required) = object.get("required") {
                    if let Some(required) = required.as_array() {
                        if required.iter().any(|entry| !entry.is_string()) {
                            violations.push(format!("{path}.required must be an array of strings"));
                        } else {
                            let empty = Map::new();
                            let properties = object
                                .get("properties")
                                .and_then(Value::as_object)
                                .unwrap_or(&empty);
                            for key in required.iter().filter_map(Value::as_str) {
                                if !properties.contains_key(key) {
                                    violations.push(format!(
                                        "{path}.required names \"{key}\" which is not in properties"
                                    ));
                                }
                            }
                        }
                    } else {
                        violations.push(format!("{path}.required must be an array of strings"));
                    }
                }
                if object.contains_key("additionalProperties")
                    && !object["additionalProperties"].is_boolean()
                {
                    violations.push(format!("{path}.additionalProperties must be a boolean"));
                }
            }
            "array" => {
                if let Some(items) = object.get("items") {
                    check(items, &format!("{path}.items"), violations);
                }
            }
            scalar => {
                if let Some(values) = object.get("enum") {
                    let valid = values.as_array().is_some_and(|entries| {
                        !entries.is_empty()
                            && entries.iter().all(|entry| scalar_matches(scalar, entry))
                    });
                    if !valid {
                        violations.push(format!(
                            "{path}.enum must be a non-empty array of {scalar} values"
                        ));
                    }
                }
                if let Some(constant) = object.get("const") {
                    if !scalar_matches(scalar, constant) {
                        violations.push(format!("{path}.const must be a {scalar} value"));
                    } else if let Some(entries) = object.get("enum").and_then(Value::as_array)
                        && entries.iter().all(|entry| scalar_matches(scalar, entry))
                        && !entries.contains(constant)
                    {
                        violations.push(format!(
                            "{path}.const must be one of {path}.enum when both are declared"
                        ));
                    }
                }
            }
        }
    }

    let mut violations = Vec::new();
    check(schema, "schema", &mut violations);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(SchemaError::new(violations))
    }
}

/// Compile one author-facing value schema to the enforced raw JSON Schema subset.
pub fn value_schema_spec_to_json_schema(spec: &Value) -> Result<Value, SchemaError> {
    let compiled = compile_value_schema_at(spec, "schema", false)?;
    assert_supported_json_schema(&compiled)?;
    Ok(compiled)
}

/// Compile an implicit open parameter-object schema to raw JSON Schema.
pub fn parameter_schema_spec_to_json_schema(spec: &Value) -> Result<Value, SchemaError> {
    let (properties, required) = compile_property_map(spec, "parameters")?;
    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert(
            "required".into(),
            Value::Array(required.into_iter().map(Value::String).collect()),
        );
    }
    let schema = Value::Object(schema);
    assert_supported_json_schema(&schema)?;
    Ok(schema)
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

fn scalar_value_validation(schema: &Map<String, Value>, value: &Value, path: &str) -> Vec<String> {
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return vec![format!(
            "\"{}\" must be one of {}",
            diagnostic_path(path),
            dsh_prelude::serde_json::to_string(allowed)
                .unwrap_or_else(|_| "<unprintable enum>".into())
        )];
    }
    if let Some(constant) = schema.get("const")
        && constant != value
    {
        return vec![format!(
            "\"{}\" must be {}",
            diagnostic_path(path),
            dsh_prelude::serde_json::to_string(constant)
                .unwrap_or_else(|_| "<unprintable const>".into())
        )];
    }
    Vec::new()
}

fn validate_node(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    let Some(object) = schema.as_object() else {
        return vec![format!(
            "\"{}\" must be a lossless JSON value",
            diagnostic_path(path)
        )];
    };
    if let Some(branches) = object.get("oneOf").and_then(Value::as_array) {
        let matches = branches
            .iter()
            .filter(|branch| validate_node(branch, value, path).is_empty())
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
    let Some(kind) = object.get("type").and_then(Value::as_str) else {
        // Every serde_json::Value has already passed the lossless JSON boundary.
        return Vec::new();
    };
    match kind {
        "object" => {
            let Some(input) = value.as_object() else {
                return vec![format!("\"{}\" must be an object", diagnostic_path(path))];
            };
            let empty = Map::new();
            let properties = object
                .get("properties")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let mut violations = Vec::new();
            if let Some(required) = object.get("required").and_then(Value::as_array) {
                for key in required.iter().filter_map(Value::as_str) {
                    if !input.contains_key(key) {
                        violations.push(format!(
                            "missing required property \"{}\"",
                            property_path(path, key)
                        ));
                    }
                }
            }
            for (key, child_schema) in properties {
                if let Some(child) = input.get(key) {
                    violations.extend(validate_node(
                        child_schema,
                        child,
                        &property_path(path, key),
                    ));
                }
            }
            if object.get("additionalProperties") == Some(&Value::Bool(false)) {
                for key in input.keys() {
                    if !properties.contains_key(key) {
                        violations.push(format!(
                            "\"{}\" is not a declared property (additionalProperties: false)",
                            property_path(path, key)
                        ));
                    }
                }
            }
            violations
        }
        "array" => {
            let Some(items) = value.as_array() else {
                return vec![format!("\"{}\" must be an array", diagnostic_path(path))];
            };
            let Some(item_schema) = object.get("items") else {
                return Vec::new();
            };
            let mut violations = Vec::new();
            for (index, item) in items.iter().enumerate() {
                violations.extend(validate_node(
                    item_schema,
                    item,
                    &format!("{path}[{index}]"),
                ));
            }
            violations
        }
        "string" => {
            if value.is_string() {
                scalar_value_validation(object, value, path)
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
                scalar_value_validation(object, value, path)
            }
        }
        "integer" => {
            if !is_json_integer(value) {
                vec![format!("\"{}\" must be an integer", diagnostic_path(path))]
            } else {
                scalar_value_validation(object, value, path)
            }
        }
        "boolean" => {
            if value.is_boolean() {
                scalar_value_validation(object, value, path)
            } else {
                vec![format!("\"{}\" must be a boolean", diagnostic_path(path))]
            }
        }
        "null" => {
            if value.is_null() {
                scalar_value_validation(object, value, path)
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

/// Validate a JSON value against an asserted schema, returning violations in schema-walk order.
pub fn validate_json_schema_value(schema: &Value, value: &Value, path: &str) -> Vec<String> {
    validate_node(schema, value, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parameter_schema_compiles_required_and_json_leaves() {
        let compiled = parameter_schema_spec_to_json_schema(&json!({
            "command": { "type": "string", "required": true },
            "payload": { "type": "json" },
            "nested": {
                "type": "object",
                "additionalProperties": false,
                "properties": { "count": { "type": "integer" } }
            }
        }))
        .unwrap();
        assert_eq!(compiled["type"], json!("object"));
        assert_eq!(compiled["required"], json!(["command"]));
        assert_eq!(compiled["properties"]["payload"], json!({}));
        assert_eq!(
            compiled["properties"]["nested"]["properties"]["count"]["type"],
            json!("integer")
        );
    }

    #[test]
    fn validation_matches_typescript_diagnostics() {
        let schema = json!({
            "type": "object",
            "properties": { "command": { "type": "string" } },
            "required": ["command"],
            "additionalProperties": false
        });
        assert_eq!(
            validate_json_schema_value(&schema, &json!({"extra": 1}), ""),
            [
                "missing required property \"command\"",
                "\"extra\" is not a declared property (additionalProperties: false)"
            ]
        );
        assert_eq!(
            validate_json_schema_value(&schema, &json!({"command": 3}), ""),
            ["\"command\" must be a string"]
        );
    }
}
