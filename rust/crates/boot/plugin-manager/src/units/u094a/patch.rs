//! Pure enablement-patch decisions used by the comment-preserving file editor.

use serde_json::Value;

/// Flatten entries depth-first, following only groups addressable by patch composition.
pub fn flatten_entries(rows: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    fn visit(row: &Value, out: &mut Vec<Value>) {
        out.push(row.clone());
        if row.get("group").and_then(Value::as_bool).unwrap_or(false) {
            if let Some(children) = row.get("config").and_then(Value::as_array) {
                for child in children {
                    visit(child, out);
                }
            }
        }
    }
    for row in rows {
        visit(row, &mut out);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnabledPatchEdit {
    /// Existing matching override already carries the desired value.
    Unchanged,
    /// Replace the last matching override's `disabled` value.
    Update { index: usize, disabled: bool },
    /// Remove a switch-only override because remaining layers already imply the desired state.
    Remove { index: usize },
    /// Append `{id, disabled}` after existing insertions.
    Append { id: String, disabled: bool },
}

fn literal_disabled(row: &Value) -> Option<bool> {
    row.get("disabled").and_then(Value::as_bool)
}

fn implied_disabled(composed_without_patch: &[Value], id: &str) -> Option<bool> {
    flatten_entries(composed_without_patch)
        .iter()
        .rev()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
        .map(|entry| literal_disabled(entry).unwrap_or(false))
}

fn only_switch(patch: &Value) -> bool {
    patch.as_object().is_some_and(|object| {
        object.contains_key("id")
            && object.contains_key("disabled")
            && object.keys().all(|key| key == "id" || key == "disabled")
            && object["disabled"].is_boolean()
    })
}

/// Decide the semantic edit for one enablement request. The caller's YAML editor
/// applies this decision while preserving comments and anchors.
pub fn plugin_enabled_patch(
    patches: &[Value],
    composed_without_each: impl Fn(usize) -> Vec<Value>,
    composed_with_append: &[Value],
    id: &str,
    name: &str,
    enabled: bool,
) -> EnabledPatchEdit {
    let desired_disabled = !enabled;
    let mut target: Option<usize> = None;
    for (index, patch) in patches.iter().enumerate().rev() {
        let Some(object) = patch.as_object() else {
            continue;
        };
        if object.get("id").and_then(Value::as_str) != Some(id) || object.contains_key("insert") {
            continue;
        }
        if object
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|expected| expected == name)
        {
            target = Some(index);
            break;
        }
    }
    if let Some(index) = target {
        let patch = &patches[index];
        let implied = implied_disabled(&composed_without_each(index), id) == Some(desired_disabled);
        if only_switch(patch) && implied {
            return EnabledPatchEdit::Remove { index };
        }
        if literal_disabled(patch) == Some(desired_disabled) {
            return EnabledPatchEdit::Unchanged;
        }
        return EnabledPatchEdit::Update {
            index,
            disabled: desired_disabled,
        };
    }
    if implied_disabled(composed_with_append, id) == Some(desired_disabled) {
        EnabledPatchEdit::Unchanged
    } else {
        EnabledPatchEdit::Append {
            id: id.into(),
            disabled: desired_disabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flattens_group_children_depth_first() {
        let rows = vec![
            json!({"id":"a","group":true,"config":[{"id":"b","group":true,"config":[{"id":"c"}]}]}),
        ];
        let ids: Vec<_> = flatten_entries(&rows)
            .iter()
            .map(|v| v["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn chooses_update_remove_append_or_unchanged() {
        let patches = vec![json!({"id":"x","name":"pkg","disabled":true})];
        assert_eq!(
            plugin_enabled_patch(&patches, |_| vec![], &[], "x", "pkg", true),
            EnabledPatchEdit::Update {
                index: 0,
                disabled: false
            }
        );
        assert_eq!(
            plugin_enabled_patch(
                &[json!({"id":"x","disabled":true})],
                |_| vec![json!({"id":"x","disabled":true})],
                &[],
                "x",
                "pkg",
                false
            ),
            EnabledPatchEdit::Remove { index: 0 }
        );
        assert_eq!(
            plugin_enabled_patch(&[], |_| vec![], &[json!({"id":"x"})], "x", "pkg", false),
            EnabledPatchEdit::Append {
                id: "x".into(),
                disabled: true
            }
        );
    }
}
