//! Type-specific horizontal previews and safe raw JSON presentation.

use serde_json::Value;

/// Maximum text length of a horizontal row preview.
pub const INSPECTOR_PREVIEW_LIMIT: usize = 240;

fn preview(value: &Value, depth: usize, hidden_root_fields: &[&str]) -> String {
    match value {
        Value::String(text) => text.chars().take(180).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) => value.to_string(),
        Value::Array(items) if depth > 1 => format!("[{}]", items.len()),
        Value::Object(_) if depth > 1 => "{…}".to_owned(),
        Value::Array(items) => items
            .iter()
            .take(5)
            .map(|item| preview(item, depth + 1, hidden_root_fields))
            .collect::<Vec<_>>()
            .join(" · ")
            .chars()
            .take(INSPECTOR_PREVIEW_LIMIT)
            .collect(),
        Value::Object(object) => {
            let delta_fields: Option<&[&str]> = object
                .get("type")
                .and_then(Value::as_str)
                .and_then(|kind| match kind {
                    "tool-call-delta" => Some(&["argumentsDelta"][..]),
                    "reasoning-delta" => Some(&["text"][..]),
                    _ => None,
                });
            let entries: Vec<(&String, &Value)> = object
                .iter()
                .filter(|(key, _)| {
                    !(depth == 0
                        && (key.eq_ignore_ascii_case("time")
                            || hidden_root_fields.iter().any(|hidden| hidden == key)))
                        && match delta_fields {
                            Some(fields) => fields.contains(&key.as_str()),
                            None => !["type", "seq", "sequence"]
                                .contains(&key.to_ascii_lowercase().as_str()),
                        }
                })
                .collect();
            if entries.len() == 1 {
                return preview(entries[0].1, depth + 1, hidden_root_fields);
            }
            entries
                .into_iter()
                .take(5)
                .map(|(key, item)| {
                    format!("{key}: {}", preview(item, depth + 1, hidden_root_fields))
                })
                .collect::<Vec<_>>()
                .join(" · ")
                .chars()
                .take(INSPECTOR_PREVIEW_LIMIT)
                .collect()
        }
    }
}

/// Format horizontal data with type-specific delta fields and bounded nesting.
pub fn inspector_preview(value: &Value, hidden_root_fields: &[&str]) -> String {
    preview(value, 0, hidden_root_fields)
}

/// Serialize raw details without allowing formatting failure to retire the view.
/// Native JSON values are acyclic by construction; circular live-object graphs are
/// projected before reaching this serializer and retain the `[Circular]` marker text.
pub fn inspector_json(value: &Value) -> InspectorJsonResult {
    match serde_json::to_string_pretty(value) {
        Ok(text) => InspectorJsonResult {
            text,
            failed: false,
        },
        Err(error) => InspectorJsonResult {
            text: error.to_string(),
            failed: true,
        },
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorJsonResult {
    pub text: String,
    pub failed: bool,
}

/// One original field or collection entry, evaluated only when its parent is expanded.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorObjectEntry {
    pub key: String,
    pub name: String,
    pub value: Value,
    pub accessor: bool,
    /// An array slot without an own property, distinct from an explicit undefined value.
    pub absent: bool,
    /// Synthetic disclosure for non-index collection properties.
    pub properties: bool,
}

/// Shallow, typed runtime-object inspection without recursive child evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorObjectValue {
    pub label: String,
    pub expandable: bool,
    value: Value,
}

impl InspectorObjectValue {
    pub fn new(value: Value) -> Self {
        let (label, expandable) = match &value {
            Value::Object(object) => (format!("Object({})", object.len()), true),
            Value::Array(items) => (format!("Array({})", items.len()), true),
            Value::String(text) => (
                serde_json::to_string(text).unwrap_or_else(|_| text.clone()),
                false,
            ),
            Value::Null => ("null".to_owned(), false),
            Value::Bool(value) => (value.to_string(), false),
            Value::Number(value) => (value.to_string(), false),
        };
        Self {
            label,
            expandable,
            value,
        }
    }

    /// Enumerate one level without descending into children.
    pub fn entries(&self) -> Vec<InspectorObjectEntry> {
        match &self.value {
            Value::Object(object) => object
                .iter()
                .map(|(key, value)| InspectorObjectEntry {
                    key: key.clone(),
                    name: key.clone(),
                    value: value.clone(),
                    accessor: false,
                    absent: false,
                    properties: false,
                })
                .collect(),
            Value::Array(items) => {
                let mut entries = Vec::with_capacity(items.len() + 1);
                entries.push(InspectorObjectEntry {
                    key: "properties".to_owned(),
                    name: String::new(),
                    value: serde_json::json!({ "length": items.len() }),
                    accessor: false,
                    absent: false,
                    properties: true,
                });
                entries.extend(items.iter().enumerate().map(|(index, value)| {
                    InspectorObjectEntry {
                        key: index.to_string(),
                        name: index.to_string(),
                        value: value.clone(),
                        accessor: false,
                        absent: false,
                        properties: false,
                    }
                }));
                entries
            }
            _ => Vec::new(),
        }
    }
}

/// Format epoch milliseconds exactly like `new Date(time).toISOString().slice(11, 23)`.
/// Invalid or out-of-range timestamps render as an empty cell, matching the table's absent-time cell.
pub fn inspector_time_utc_millis(time: Option<f64>) -> String {
    let Some(time) = time.filter(|time| time.is_finite()) else {
        return String::new();
    };
    let milliseconds = time as i64;
    chrono::DateTime::from_timestamp_millis(milliseconds)
        .map_or_else(String::new, |time| time.format("%H:%M:%S%.3f").to_string())
}
