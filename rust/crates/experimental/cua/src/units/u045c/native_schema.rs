//! Build-time native admission metadata derived from the shared operation definitions.
//!
//! Port of `native-schema.ts`. Schemas are plain JSON Schema values (the zod
//! `toJSONSchema` output shape); the transformations are byte-exact.

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::serde_json::{Map, Value, json};

/// Tables derived from the wire schema: per-method field names, string enum values,
/// and the complete native request schema document.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeProtocol {
    pub fields: BTreeMap<String, BTreeSet<String>>,
    pub enums: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    pub json: String,
}

fn object(schema: &Value) -> Result<&Map<String, Value>, String> {
    schema
        .as_object()
        .ok_or_else(|| "CUA protocol requires an object schema at this position".to_owned())
}

fn variants(schema: &Value) -> Vec<Value> {
    if let Some(object) = schema.as_object() {
        for key in ["anyOf", "oneOf"] {
            if let Some(Value::Array(items)) = object.get(key) {
                return items.clone();
            }
        }
    }
    vec![schema.clone()]
}

/// Derive native request schemas and admission fields from the shared operation
/// definitions.
/// @param operations JSON-Schema documents for every operation object, each with
/// `properties.method.const` and object/union `properties.params` (already including
/// `NativeOnlyOperations` and provider-private operations).
/// @param platform_fields Additional native protocol fields per method, as JSON
/// Schema object fragments (`properties`/`required`).
pub fn native_protocol(
    operations: &[Value],
    platform_fields: &BTreeMap<String, Value>,
) -> Result<NativeProtocol, String> {
    let mut schemas: Vec<Value> = operations.to_vec();
    let mut fields: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut enums: BTreeMap<String, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    for schema_value in schemas.iter_mut() {
        let schema = schema_value
            .as_object_mut()
            .ok_or("operation schema must be an object")?;
        let properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .ok_or("operation schema requires properties")?;
        let method = properties
            .get("method")
            .and_then(|m| m.as_object())
            .and_then(|m| m.get("const"))
            .and_then(Value::as_str)
            .ok_or("CUA method must be one string literal")?
            .to_owned();
        let params_schema = properties
            .get("params")
            .cloned()
            .ok_or("operation schema requires params")?;
        let native_variants: Vec<Value> = variants(&params_schema)
            .into_iter()
            .filter(|variant| {
                let relative = variant
                    .as_object()
                    .and_then(|v| v.get("properties"))
                    .and_then(Value::as_object)
                    .and_then(|p| p.get("relative"));
                match relative {
                    None => true,
                    Some(Value::Bool(_)) => true,
                    Some(Value::Object(obj)) => obj.get("const") != Some(&Value::Bool(true)),
                    _ => true,
                }
            })
            .collect();
        let params = if native_variants.len() == 1 {
            native_variants[0].clone()
        } else {
            json!({ "anyOf": native_variants })
        };
        let extension = platform_fields.get(&method).cloned();
        let mut names = BTreeSet::new();
        let mut values: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut rewritten_variants = Vec::new();
        for variant in variants(&params) {
            let Value::Object(mut variant_object) = variant else {
                return Err(format!("Host fields require object parameters: {method}"));
            };
            // The Host resolves image pixels and relative coordinates before native dispatch.
            if let Some(Value::Object(props)) = variant_object.get_mut("properties") {
                props.remove("relative");
            }
            if let Some(Value::Array(required)) = variant_object.get_mut("required") {
                required.retain(|name| name.as_str() != Some("relative"));
            }
            if let Some(extension_schema) = &extension {
                let extra = object(extension_schema)?;
                if variant_object.get("type") != Some(&Value::String("object".into())) {
                    return Err(format!("Host fields require object parameters: {method}"));
                }
                let mut merged = variant_object
                    .get("properties")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if let Some(Value::Object(extra_props)) = extra.get("properties") {
                    for (key, value) in extra_props {
                        merged.insert(key.clone(), value.clone());
                    }
                }
                variant_object.insert("properties".into(), Value::Object(merged));
                let mut required: Vec<Value> = variant_object
                    .get("required")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some(Value::Array(extra_required)) = extra.get("required") {
                    for item in extra_required {
                        if !required.contains(item) {
                            required.push(item.clone());
                        }
                    }
                }
                if !required.is_empty() {
                    variant_object.insert("required".into(), Value::Array(required));
                }
            }
            rewritten_variants.push(Value::Object(variant_object));
        }
        let source = params.as_object();
        let rewritten_params = if rewritten_variants.len() == 1
            && !source.is_some_and(|p| p.contains_key("anyOf") || p.contains_key("oneOf"))
        {
            rewritten_variants[0].clone()
        } else if source.is_some_and(|p| p.contains_key("anyOf")) {
            json!({ "anyOf": rewritten_variants })
        } else if source.is_some_and(|p| p.contains_key("oneOf")) {
            json!({ "oneOf": rewritten_variants })
        } else {
            rewritten_variants[0].clone()
        };
        for variant in variants(&rewritten_params) {
            if let Some(props) = variant
                .as_object()
                .and_then(|v| v.get("properties"))
                .and_then(Value::as_object)
            {
                for (name, raw) in props {
                    names.insert(name.clone());
                    let property = object(raw)?;
                    let item_schema =
                        if property.get("type") == Some(&Value::String("array".into())) {
                            match property.get("items") {
                                Some(items @ Value::Object(_)) => object(items)?,
                                _ => property,
                            }
                        } else {
                            property
                        };
                    if let Some(Value::Array(allowed)) = item_schema.get("enum") {
                        let strings: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
                        if !strings.is_empty() {
                            let union = values.entry(name.clone()).or_default();
                            for value in strings {
                                union.insert(value.to_owned());
                            }
                        }
                    }
                }
            }
        }
        let mut new_properties = Map::new();
        new_properties.insert("id".into(), json!({ "type": "string" }));
        for (key, value) in schema
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
        {
            if key == "params" {
                new_properties.insert("params".into(), rewritten_params.clone());
            } else {
                new_properties.insert(key, value);
            }
        }
        if !new_properties.contains_key("params") {
            new_properties.insert("params".into(), rewritten_params.clone());
        }
        schema.insert("properties".into(), Value::Object(new_properties));
        schema.insert("required".into(), json!(["id", "method", "params"]));
        // Each embedded resource resolves recursive JSON references against its own definitions.
        if schema.contains_key("$defs") {
            schema.insert(
                "$id".into(),
                Value::String(format!("urn:deepseek-harness:cua:request:{method}")),
            );
        }
        schema.remove("$schema");
        fields.insert(method.clone(), names);
        if !values.is_empty() {
            enums.insert(method.clone(), values);
        }
    }
    let document = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$comment": "Generated from the shared CUA operation schema. Do not edit.",
        "title": "dsh-cua native request",
        "description": "The Host resolves resource limits before dispatch. Private continuations are available only to the Host. App handles and snapshots belong to one helper; coordinates use window-local native units.",
        "oneOf": schemas,
    });
    let mut json_text =
        dsh_prelude::serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
    json_text.push('\n');
    Ok(NativeProtocol {
        fields,
        enums,
        json: json_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operation(method: &str, params: Value) -> Value {
        json!({
            "type": "object",
            "properties": {
                "method": { "const": method },
                "params": params
            },
            "required": ["method", "params"],
            "$schema": "https://json-schema.org/draft/2020-12/schema"
        })
    }

    #[test]
    fn derives_fields_enums_and_envelope() {
        let click = operation(
            "click",
            json!({
                "anyOf": [
                    {
                        "type": "object",
                        "properties": {
                            "appHandle": {"type": "string"},
                            "relative": {"const": true},
                            "mouseButton": {"enum": ["left", "right", "middle"]}
                        },
                        "required": ["appHandle", "relative"]
                    },
                    {
                        "type": "object",
                        "properties": {
                            "appHandle": {"type": "string"},
                            "relative": {"const": false},
                            "mouseButton": {"enum": ["left", "right"]}
                        },
                        "required": ["appHandle"]
                    }
                ]
            }),
        );
        let result = native_protocol(&[click], &BTreeMap::new()).unwrap();
        let fields = &result.fields["click"];
        assert!(fields.contains("appHandle"));
        assert!(fields.contains("mouseButton"));
        // relative is stripped before native dispatch; a single surviving variant
        // collapses to a plain object schema (matching the TypeScript derivation).
        let document: Value = dsh_prelude::serde_json::from_str(&result.json).unwrap();
        let params = &document["oneOf"][0]["properties"]["params"];
        assert!(params.is_object());
        assert!(!params.as_object().unwrap().contains_key("anyOf"));
        assert!(
            !params["properties"]
                .as_object()
                .unwrap()
                .contains_key("relative")
        );
        let enum_values = &result.enums["click"]["mouseButton"];
        assert!(enum_values.contains("left"));
        assert!(enum_values.contains("right"));
        assert!(result.json.ends_with('\n'));
        assert_eq!(
            document["$comment"],
            json!("Generated from the shared CUA operation schema. Do not edit.")
        );
        assert_eq!(
            document["oneOf"][0]["required"],
            json!(["id", "method", "params"])
        );
    }

    #[test]
    fn platform_fields_merge_and_extend_required() {
        let drag = operation(
            "drag",
            json!({
                "type": "object",
                "properties": {"appHandle": {"type": "string"}},
                "required": ["appHandle"]
            }),
        );
        let mut platforms = BTreeMap::new();
        platforms.insert(
            "drag".to_owned(),
            json!({
                "properties": {
                    "durationMs": {"type": "integer"},
                    "steps": {"type": "integer"}
                },
                "required": ["durationMs", "steps"]
            }),
        );
        let result = native_protocol(&[drag], &platforms).unwrap();
        let document: Value = dsh_prelude::serde_json::from_str(&result.json).unwrap();
        let params = &document["oneOf"][0]["properties"]["params"];
        assert!(
            params["properties"]
                .as_object()
                .unwrap()
                .contains_key("durationMs")
        );
        let required = params["required"].as_array().unwrap();
        assert!(required.contains(&json!("durationMs")));
        assert!(required.contains(&json!("appHandle")));
    }
}
