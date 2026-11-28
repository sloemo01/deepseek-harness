//! Native binding from Models' schema seam to the shared settings schema implementation.

use dsh_client_ui_settings::units::u155a::schema::{
    self as settings_schema, SettingsSchemaService,
};
use dsh_prelude::{anyhow::anyhow, serde_json::Value};

use super::SettingsSchemaOperations;

fn reference_name(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|number| number.to_string()))
}

fn envelope_root(root: &Value) -> Option<&Value> {
    if let Some(refs) = root.get("refs") {
        let uid = reference_name(root.get("uid")?)?;
        refs.get(&uid)
    } else {
        Some(root)
    }
}

fn resolve<'a>(root: &'a Value, node: &'a Value) -> Option<&'a Value> {
    if node.get("type").and_then(Value::as_str).is_some() {
        return Some(node);
    }
    let name = reference_name(node)?;
    root.get("refs")?.get(&name).and_then(|node| {
        node.get("type")
            .and_then(Value::as_str)
            .and_then(|_| Some(node))
    })
}

fn schema_child<'a>(root: &'a Value, node: &'a Value, key: &str) -> Option<&'a Value> {
    let node = resolve(root, node)?;
    let next = match node.get("type").and_then(Value::as_str)? {
        "object" => node.get("dict")?.get(key)?,
        "dict" | "array" => node.get("inner")?,
        "tuple" => node.get("list")?.get(key.parse::<usize>().ok()?)?,
        _ => return None,
    };
    resolve(root, next)
}

fn inline_schema(
    value: &Value,
    refs: &dsh_prelude::serde_json::Map<String, Value>,
    active: &mut Vec<String>,
) -> Value {
    if value.get("type").and_then(Value::as_str).is_some() {
        let mut node = value.clone();
        if let Some(dict) = node.get_mut("dict").and_then(Value::as_object_mut) {
            for child in dict.values_mut() {
                *child = inline_schema(child, refs, active);
            }
        }
        for relation in ["inner", "sKey"] {
            if let Some(child) = node.get_mut(relation) {
                *child = inline_schema(child, refs, active);
            }
        }
        if let Some(list) = node.get_mut("list").and_then(Value::as_array_mut) {
            for child in list {
                *child = inline_schema(child, refs, active);
            }
        }
        return node;
    }
    let Some(name) = reference_name(value) else {
        return value.clone();
    };
    if active.iter().any(|item| item == &name) {
        return value.clone();
    }
    let Some(target) = refs.get(&name) else {
        return value.clone();
    };
    active.push(name);
    let inlined = inline_schema(target, refs, active);
    active.pop();
    inlined
}

fn denormalize(serialized: &Value) -> Value {
    let Some(refs) = serialized.get("refs").and_then(Value::as_object) else {
        return serialized.clone();
    };
    let root = serialized
        .get("uid")
        .and_then(reference_name)
        .and_then(|uid| refs.get(&uid))
        .unwrap_or(serialized);
    inline_schema(root, refs, &mut Vec::new())
}

/// JSON-value implementation of Models' schema callbacks. Rehydration
/// denormalizes Schemastery references so every returned node remains
/// self-contained when it is passed back for validation. Immutable draft
/// operations and validation are the shared native settings implementation.
#[derive(Default)]
pub struct NativeSettingsSchemaOperations;

impl SettingsSchemaOperations for NativeSettingsSchemaOperations {
    fn rehydrate(&self, serialized: &Value) -> Value {
        denormalize(serialized)
    }

    fn validate(&self, schema: &Value, draft: &Value) -> Option<String> {
        let service = SettingsSchemaService::default();
        let schema = service.rehydrate(schema).ok()?;
        service.validate(&schema, draft).err()
    }

    fn node_at_path<'a>(&self, root: &'a Value, path: &[&str]) -> Option<&'a Value> {
        let mut node = resolve(root, envelope_root(root)?)?;
        for key in path {
            node = schema_child(root, node, key)?;
        }
        Some(node)
    }

    fn get_path<'a>(&self, root: &'a Value, path: &[String]) -> Option<&'a Value> {
        settings_schema::get_path(root, path)
    }

    fn has_path(&self, root: &Value, path: &[String]) -> bool {
        settings_schema::has_path(root, path)
    }

    fn set_path(
        &self,
        root: &Value,
        path: &[String],
        value: Value,
    ) -> dsh_prelude::anyhow::Result<Value> {
        settings_schema::set_path(root, path, value).map_err(|message| anyhow!(message))
    }

    fn delete_path(&self, root: &Value, path: &[String]) -> dsh_prelude::anyhow::Result<Value> {
        settings_schema::delete_path(root, path)
            .map(|value| value.into_owned())
            .map_err(|message| anyhow!(message))
    }
}
