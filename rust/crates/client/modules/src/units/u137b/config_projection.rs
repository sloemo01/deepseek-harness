//! Projection of volatile plugin Config values onto browser-synced JSON.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u137c::SyncedConfigValues;

/// Schemastery node fields the projection reads.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volatile: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchemaNode {
    #[serde(rename = "type")]
    pub type_name: String,
    #[serde(default)]
    pub meta: SchemaMeta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dict: Option<BTreeMap<String, SchemaNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner: Option<Box<SchemaNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<Vec<SchemaNode>>,
}

impl SchemaMeta {
    fn secret(&self) -> bool {
        self.role.as_ref().and_then(Value::as_str) == Some("secret")
    }

    fn volatile(&self) -> bool {
        self.volatile.as_ref().and_then(Value::as_bool) == Some(true)
    }
}

/// A volatile Config position: either an already materialized JSON value or
/// the native equivalent of Cordis's volatile reference object.
#[derive(Clone)]
pub enum EffectiveValue {
    Value(Value),
    Reference(Arc<dyn Fn() -> Value + Send + Sync>),
}

impl EffectiveValue {
    fn get(&self) -> Value {
        match self {
            Self::Value(value) => value.clone(),
            Self::Reference(read) => read(),
        }
    }
}

pub type EffectiveConfig = BTreeMap<String, EffectiveValue>;

pub fn is_reference(value: &EffectiveValue) -> bool {
    matches!(value, EffectiveValue::Reference(_))
}

pub fn is_record(value: &Value) -> bool {
    value.is_object()
}

fn part<'a>(node: &'a SchemaNode, key: &str) -> Result<SchemaNodePart<'a>, String> {
    match key {
        "dict" => node
            .dict
            .as_ref()
            .map(SchemaNodePart::Dict)
            .ok_or_else(|| format!("client-modules: {} schema has no dict", node.type_name)),
        "inner" => node
            .inner
            .as_deref()
            .map(SchemaNodePart::Node)
            .ok_or_else(|| format!("client-modules: {} schema has no inner", node.type_name)),
        "list" => node
            .list
            .as_ref()
            .map(SchemaNodePart::List)
            .ok_or_else(|| format!("client-modules: {} schema has no list", node.type_name)),
        _ => unreachable!("fixed schema child keys"),
    }
}

enum SchemaNodePart<'a> {
    Dict(&'a BTreeMap<String, SchemaNode>),
    Node(&'a SchemaNode),
    List(&'a Vec<SchemaNode>),
}

/// Strip secret positions. `None` is the JSON-invisible `undefined` result;
/// JSON null remains `Some(Value::Null)`.
fn strip_secrets(node: &SchemaNode, value: Option<&Value>) -> Result<Option<Value>, String> {
    if value.is_none() || node.meta.secret() {
        return Ok(None);
    }
    let value = value.expect("checked above");
    match node.type_name.as_str() {
        "object" => {
            if !value.is_object() {
                return Ok(Some(value.clone()));
            }
            let object = value.as_object().expect("checked above");
            let Some(dict) = node.dict.as_ref() else {
                return Err(format!(
                    "client-modules: {} schema has no dict",
                    node.type_name
                ));
            };
            let mut rebuilt = serde_json::Map::new();
            for (key, entry) in object {
                if !dict.contains_key(key) {
                    rebuilt.insert(key.clone(), entry.clone());
                }
            }
            for (key, child) in dict {
                if let Some(stripped) = strip_secrets(child, object.get(key))? {
                    rebuilt.insert(key.clone(), stripped);
                }
            }
            Ok(Some(Value::Object(rebuilt)))
        }
        "dict" => {
            let Some(inner) = node.inner.as_deref() else {
                return Err(format!(
                    "client-modules: {} schema has no inner",
                    node.type_name
                ));
            };
            if !value.is_object() {
                return Ok(Some(value.clone()));
            }
            let mut rebuilt = serde_json::Map::new();
            for (key, entry) in value.as_object().expect("checked above") {
                if let Some(stripped) = strip_secrets(inner, Some(entry))? {
                    rebuilt.insert(key.clone(), stripped);
                }
            }
            Ok(Some(Value::Object(rebuilt)))
        }
        "array" => {
            let Some(inner) = node.inner.as_deref() else {
                return Err(format!(
                    "client-modules: {} schema has no inner",
                    node.type_name
                ));
            };
            if !value.is_array() {
                return Ok(Some(value.clone()));
            }
            let mut rebuilt = Vec::new();
            for entry in value.as_array().expect("checked above") {
                if let Some(stripped) = strip_secrets(inner, Some(entry))? {
                    rebuilt.push(stripped);
                }
            }
            Ok(Some(Value::Array(rebuilt)))
        }
        "union" | "intersect" => {
            let Some(list) = node.list.as_ref() else {
                return Err(format!(
                    "client-modules: {} schema has no list",
                    node.type_name
                ));
            };
            let mut current = Some(value.clone());
            for child in list {
                current = strip_secrets(child, current.as_ref())?;
            }
            Ok(current)
        }
        "transform" => {
            let Some(inner) = node.inner.as_deref() else {
                return Err(format!(
                    "client-modules: {} schema has no inner",
                    node.type_name
                ));
            };
            strip_secrets(inner, Some(value))
        }
        _ => Ok(Some(value.clone())),
    }
}

/// Top-level object fields of a Config schema; intersections contribute each object member.
fn top_fields(node: &SchemaNode) -> Result<Vec<(String, SchemaNode)>, String> {
    match node.type_name.as_str() {
        "object" => {
            let Some(dict) = node.dict.as_ref() else {
                return Err(format!(
                    "client-modules: {} schema has no dict",
                    node.type_name
                ));
            };
            Ok(dict
                .iter()
                .map(|(key, child)| (key.clone(), child.clone()))
                .collect())
        }
        "intersect" => {
            let Some(list) = node.list.as_ref() else {
                return Err(format!(
                    "client-modules: {} schema has no list",
                    node.type_name
                ));
            };
            let mut fields = Vec::new();
            for child in list {
                fields.extend(top_fields(child)?);
            }
            Ok(fields)
        }
        _ => Ok(Vec::new()),
    }
}

/// Whether a Config schema declares at least one top-level volatile field.
pub fn has_synced_fields(schema: &SchemaNode) -> Result<bool, String> {
    Ok(top_fields(schema)?
        .into_iter()
        .any(|(_, node)| node.meta.volatile()))
}

/// Project a running plugin's effective Config onto browser-synced values.
/// Volatile references are read exactly once here, as `ref.get()` is in the host.
pub fn synced_values_from_effective(
    schema: &SchemaNode,
    effective: &EffectiveConfig,
    id: &str,
) -> Result<Option<SyncedConfigValues>, String> {
    let fields = top_fields(schema)?
        .into_iter()
        .filter(|(_, node)| node.meta.volatile())
        .collect::<Vec<_>>();
    if fields.is_empty() {
        return Ok(None);
    }
    let mut values = SyncedConfigValues::new();
    for (key, node) in fields {
        let raw = effective.get(&key);
        let stripped = strip_secrets(&node, raw.map(EffectiveValue::get).as_ref())?;
        let Some(stripped) = stripped else {
            continue;
        };
        // `Value` is already lossless JSON in Rust. The wire-boundary parser is
        // therefore the point at which non-lossless host values are rejected.
        let json = serde_json::to_string(&stripped)
            .ok()
            .and_then(|body| serde_json::from_str::<Value>(&body).ok())
            .ok_or_else(|| {
                format!(
                    "client-modules: {id} Config field {key} is not lossless JSON and cannot be synced to the browser"
                )
            })?;
        if json != stripped {
            return Err(format!(
                "client-modules: {id} Config field {key} is not lossless JSON and cannot be synced to the browser"
            ));
        }
        values.insert(key, json);
    }
    Ok(Some(values))
}

/// JSON convenience face for embedders whose effective Config has already been
/// materialized. Top-level reference objects are represented by
/// `synced_values_from_effective`.
pub fn synced_values(
    schema: &SchemaNode,
    effective: &Value,
    id: &str,
) -> Result<Option<SyncedConfigValues>, String> {
    let mut materialized = EffectiveConfig::new();
    if let Some(object) = effective.as_object() {
        for (key, value) in object {
            materialized.insert(key.clone(), EffectiveValue::Value(value.clone()));
        }
    }
    synced_values_from_effective(schema, &materialized, id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::Value;

    use super::*;

    fn node(type_name: &str, meta: SchemaMeta) -> SchemaNode {
        SchemaNode {
            type_name: type_name.to_owned(),
            meta,
            dict: None,
            inner: None,
            list: None,
        }
    }

    #[test]
    fn projects_volatile_fields_and_removes_secret_positions() {
        let secret = SchemaMeta {
            role: Some(Value::String("secret".into())),
            volatile: None,
        };
        let volatile = SchemaMeta {
            role: None,
            volatile: Some(Value::Bool(true)),
        };
        let mut object = node("object", volatile.clone());
        object.dict = Some(
            [
                (
                    "public".into(),
                    node(
                        "string",
                        SchemaMeta {
                            role: None,
                            volatile: None,
                        },
                    ),
                ),
                ("token".into(), node("string", secret)),
            ]
            .into_iter()
            .collect(),
        );
        let mut root = node(
            "object",
            SchemaMeta {
                role: None,
                volatile: None,
            },
        );
        root.dict = Some([("ui".into(), object)].into_iter().collect());
        assert!(has_synced_fields(&root).expect("schema parts"));
        let effective: EffectiveConfig = [(
            "ui".into(),
            EffectiveValue::Value(serde_json::json!({"public":"yes","token":"no","extra":1})),
        )]
        .into_iter()
        .collect();
        let values = synced_values_from_effective(&root, &effective, "pkg")
            .expect("projection")
            .expect("synced fields");
        assert_eq!(values["ui"], serde_json::json!({"public":"yes","extra":1}));
    }
}
