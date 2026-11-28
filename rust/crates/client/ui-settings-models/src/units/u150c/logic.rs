//! Exact ports of the ProviderEditor pure helpers: draft extraction, the
//! minimal path-op diff, layout selection, and the credential reference rule.

use dsh_prelude::serde_json::{Map, Value};

use crate::units::u155b::{RetryKind, RetryNode};
use crate::units::u155c::{SettingsNamespaceView, SettingsPathOp, SettingsSchemaOperations};

/// The per-adapter-family curated field set a namespace selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorLayout {
    Deepseek,
    PiAi,
    Unknown,
}

/// The editor layout the owning namespace selects.
pub fn layout_of(ns: &str) -> EditorLayout {
    match ns {
        "llm-deepseek" => EditorLayout::Deepseek,
        "llm-pi-ai" => EditorLayout::PiAi,
        _ => EditorLayout::Unknown,
    }
}

pub fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

/// A user-section subtree as a plain draft object (absent → empty).
pub fn draft_at(
    schema: &dyn SettingsSchemaOperations,
    namespace: &SettingsNamespaceView,
    path: &[String],
) -> Map<String, Value> {
    let mut draft = Map::new();
    let Some(user) = namespace.user.as_ref() else {
        return draft;
    };
    if let Some(Value::Object(subtree)) = schema.get_path(user, path) {
        draft = subtree.clone();
    }
    draft
}

/// Read a trimmed nonempty string field of a value addressed by one key.
pub fn string_at<'a>(
    schema: &dyn SettingsSchemaOperations,
    source: Option<&'a Value>,
    key: &str,
) -> Option<&'a str> {
    let value = schema.get_path(source?, &[key.into()])?.as_str()?;
    (!value.trim().is_empty()).then_some(value)
}

/// Write or clear one flat draft key, clearing whitespace-only values exactly
/// like the oracle's `setField`. Returns the new draft.
pub fn set_field(
    schema: &dyn SettingsSchemaOperations,
    draft: &Value,
    key: &str,
    next: Option<&str>,
) -> Value {
    let value = next.filter(|text| !text.trim().is_empty());
    match value {
        None => schema
            .delete_path(draft, &[key.into()])
            .unwrap_or_else(|_| draft.clone()),
        Some(text) => schema
            .set_path(draft, &[key.into()], Value::String(text.to_owned()))
            .unwrap_or_else(|_| draft.clone()),
    }
}

/// The minimal path ops carrying `after` over `before`, both as the card sees
/// them. Only keys the card observed are named; objects diff field by field so
/// an omitted field keeps the value an unset restores from the inherited layer.
pub fn path_ops(
    base: &[String],
    before: Option<&Value>,
    after: &Map<String, Value>,
) -> Vec<SettingsPathOp> {
    let empty = Map::new();
    let previous = match before {
        Some(Value::Object(record)) => record,
        _ => &empty,
    };
    let mut ops = Vec::new();
    for (key, value) in after {
        let prior = previous.get(key);
        if prior == Some(value) {
            continue;
        }
        let mut path = base.to_vec();
        path.push(key.clone());
        if value.is_object() && (prior.is_none() || prior.is_some_and(is_record)) {
            ops.extend(path_ops(
                &path,
                prior,
                value.as_object().expect("object checked"),
            ));
        } else {
            ops.push(SettingsPathOp::Set {
                path,
                value: value.clone(),
            });
        }
    }
    for key in previous.keys() {
        if !after.contains_key(key) {
            let mut path = base.to_vec();
            path.push(key.clone());
            ops.push(SettingsPathOp::Unset { path });
        }
    }
    ops
}

/// The credential reference this profile resolves keys through.
pub fn ref_for(
    schema: &dyn SettingsSchemaOperations,
    namespace: &SettingsNamespaceView,
    path: &[String],
    provider: &str,
) -> String {
    let named = schema
        .get_path(&namespace.value, path)
        .and_then(|profile| profile.get("apiKeyEnv"))
        .and_then(Value::as_str)
        .filter(|reference| !reference.is_empty());
    match named {
        Some(reference) => reference.to_owned(),
        None => crate::units::u155c::derive_key_ref(provider),
    }
}

/// Project a rehydrated schema node into the retry editor's recursive node
/// shape, retaining the complete node as `source` for validation.
pub fn retry_node_projection(node: &Value) -> RetryNode {
    let kind = match node.get("type").and_then(Value::as_str) {
        Some("object") => RetryKind::Object(
            node.get("dict")
                .and_then(Value::as_object)
                .map(|dict| {
                    dict.iter()
                        .map(|(key, child)| (key.clone(), retry_node_projection(child)))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        Some("union") => RetryKind::Union(
            node.get("list")
                .and_then(Value::as_array)
                .map(|branches| branches.iter().map(retry_node_projection).collect())
                .unwrap_or_default(),
        ),
        Some("array") => RetryKind::Array(Box::new(
            node.get("inner")
                .map(retry_node_projection)
                .unwrap_or(RetryNode {
                    kind: RetryKind::Other,
                    source: Value::Null,
                    default: None,
                }),
        )),
        Some("const") => RetryKind::Const(node.get("value").cloned().unwrap_or(Value::Null)),
        Some("number") => {
            let meta = node.get("meta");
            let bound = |key: &str| meta.and_then(|meta| meta.get(key)).and_then(Value::as_f64);
            RetryKind::Number {
                min: bound("min"),
                max: bound("max"),
                step: bound("step"),
            }
        }
        _ => RetryKind::Other,
    };
    RetryNode {
        kind,
        source: node.clone(),
        default: node
            .get("meta")
            .and_then(|meta| meta.get("default"))
            .cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct TestSchema;

    impl SettingsSchemaOperations for TestSchema {
        fn rehydrate(&self, serialized: &Value) -> Value {
            serialized.clone()
        }
        fn validate(&self, _: &Value, _: &Value) -> Option<String> {
            None
        }
        fn node_at_path<'a>(&self, root: &'a Value, path: &[&str]) -> Option<&'a Value> {
            path.iter().try_fold(root, |owner, key| owner.get(key))
        }
        fn get_path<'a>(&self, root: &'a Value, path: &[String]) -> Option<&'a Value> {
            path.iter().try_fold(root, |owner, key| owner.get(key))
        }
        fn has_path(&self, root: &Value, path: &[String]) -> bool {
            self.get_path(root, path).is_some()
        }
        fn set_path(
            &self,
            root: &Value,
            path: &[String],
            value: Value,
        ) -> dsh_prelude::anyhow::Result<Value> {
            let mut root = root.clone();
            let mut owner = &mut root;
            for key in path {
                if !owner.is_object() {
                    *owner = json!({});
                }
                owner = owner
                    .as_object_mut()
                    .expect("object")
                    .entry(key.clone())
                    .or_insert(Value::Null);
            }
            *owner = value;
            Ok(root)
        }
        fn delete_path(&self, root: &Value, path: &[String]) -> dsh_prelude::anyhow::Result<Value> {
            let mut root = root.clone();
            if let Some((last, parents)) = path.split_last() {
                let mut owner = &mut root;
                for key in parents {
                    owner = match owner.as_object_mut().and_then(|map| map.get_mut(key)) {
                        Some(next) => next,
                        None => return Ok(root),
                    };
                }
                if let Some(map) = owner.as_object_mut() {
                    map.remove(last);
                }
            }
            Ok(root)
        }
    }

    fn op_paths(ops: &[SettingsPathOp]) -> Vec<(&str, Vec<String>)> {
        ops.iter()
            .map(|op| match op {
                SettingsPathOp::Set { path, .. } => ("set", path.clone()),
                SettingsPathOp::Unset { path } => ("unset", path.clone()),
            })
            .collect()
    }

    #[test]
    fn path_ops_diffs_only_changed_keys_and_recovers_unsets() {
        let before = json!({"baseURL": "https://a", "retryPolicy": {"mode": "normal", "maxRetries": 2}, "gone": 1});
        let after: Map<String, Value> =
            json!({"baseURL": "https://b", "retryPolicy": {"mode": "normal", "maxRetries": 3}})
                .as_object()
                .unwrap()
                .clone();
        let ops = path_ops(&["providers".into(), "x".into()], Some(&before), &after);
        assert_eq!(
            op_paths(&ops),
            vec![
                (
                    "set",
                    vec!["providers".into(), "x".into(), "baseURL".into()]
                ),
                (
                    "set",
                    vec![
                        "providers".into(),
                        "x".into(),
                        "retryPolicy".into(),
                        "maxRetries".into()
                    ]
                ),
                ("unset", vec!["providers".into(), "x".into(), "gone".into()]),
            ]
        );
        // Unchanged input produces no ops.
        let same: Map<String, Value> = before.as_object().unwrap().clone();
        assert!(path_ops(&[], Some(&before), &same).is_empty());
    }

    #[test]
    fn path_ops_treats_a_missing_before_as_all_sets() {
        let after: Map<String, Value> = json!({"a": {"b": 1}}).as_object().unwrap().clone();
        let ops = path_ops(&["root".into()], None, &after);
        assert_eq!(
            op_paths(&ops),
            vec![("set", vec!["root".into(), "a".into(), "b".into()])]
        );
    }

    #[test]
    fn layout_follows_the_namespace() {
        assert_eq!(layout_of("llm-deepseek"), EditorLayout::Deepseek);
        assert_eq!(layout_of("llm-pi-ai"), EditorLayout::PiAi);
        assert_eq!(layout_of("other"), EditorLayout::Unknown);
    }

    #[test]
    fn whitespace_only_fields_clear_instead_of_storing() {
        let schema = TestSchema;
        let draft = json!({"displayName": "x", "baseURL": "https://a"});
        let cleared = set_field(&schema, &draft, "displayName", Some("   "));
        assert_eq!(cleared, json!({"baseURL": "https://a"}));
        let written = set_field(&schema, &draft, "displayName", Some("  named  "));
        assert_eq!(
            written,
            json!({"displayName": "  named  ", "baseURL": "https://a"})
        );
    }

    #[test]
    fn retry_projection_reads_object_union_array_const_and_number() {
        let node = json!({
            "type": "union",
            "list": [
                {"type": "object", "dict": {
                    "mode": {"type": "const", "value": "normal"},
                    "maxRetries": {"type": "number", "meta": {"min": 0, "max": 10, "step": 1, "default": 3}},
                    "retryableCodes": {"type": "array", "inner": {"type": "union", "list": [
                        {"type": "const", "value": "TIMEOUT"}
                    ]}}
                }}
            ]
        });
        let projected = retry_node_projection(&node);
        let RetryKind::Union(branches) = &projected.kind else {
            panic!("union expected");
        };
        let RetryKind::Object(fields) = &branches[0].kind else {
            panic!("object expected");
        };
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].0, "mode");
        let RetryKind::Const(value) = &fields[0].1.kind else {
            panic!("const expected");
        };
        assert_eq!(value, "normal");
        let RetryKind::Number { min, max, step } = fields[1].1.kind else {
            panic!("number expected");
        };
        assert_eq!((min, max, step), (Some(0.), Some(10.), Some(1.)));
        assert_eq!(fields[1].1.default, Some(json!(3)));
        let RetryKind::Array(item) = &fields[2].1.kind else {
            panic!("array expected");
        };
        assert!(matches!(item.kind, RetryKind::Union(_)));
    }
}
