//! Session Inspector view models: row filtering, folding, virtual layout,
//! horizontal previews, object labels, and raw JSON rendering.
//!
//! The GPUI views consume these pure models; keeping them independent preserves
//! exact scroll/disclosure behavior and makes every rule host-independent.

use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Maximum text length of a horizontal row preview.
pub const INSPECTOR_PREVIEW_LIMIT: usize = 240;
/// Fixed table row and header height, in CSS pixels.
pub const INSPECTOR_ROW_HEIGHT: f64 = 30.0;

fn scalar_preview(value: &Value) -> String {
    match value {
        Value::String(text) => text.chars().take(180).collect(),
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::Array(items) => format!("[{}]", items.len()),
        Value::Object(_) => "{…}".into(),
    }
}

fn preview(value: &Value, depth: usize, hidden_root_fields: &[String]) -> String {
    match value {
        Value::String(text) => text.chars().take(180).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) => scalar_preview(value),
        Value::Array(items) if depth > 1 => format!("[{}]", items.len()),
        Value::Array(items) => items
            .iter()
            .take(5)
            .map(|item| preview(item, depth + 1, hidden_root_fields))
            .collect::<Vec<_>>()
            .join(" · "),
        Value::Object(object) if depth > 1 => "{…}".into(),
        Value::Object(object) => {
            let delta_fields =
                object
                    .get("type")
                    .and_then(Value::as_str)
                    .and_then(|kind| match kind {
                        "tool-call-delta" => Some(vec!["argumentsDelta"]),
                        "reasoning-delta" => Some(vec!["text"]),
                        _ => None,
                    });
            let entries = object
                .iter()
                .filter(|(key, _)| {
                    if depth == 0
                        && (key.eq_ignore_ascii_case("time")
                            || hidden_root_fields.iter().any(|field| field == *key))
                    {
                        return false;
                    }
                    match &delta_fields {
                        Some(fields) => fields.iter().any(|field| field == key),
                        None => !matches!(
                            key.to_ascii_lowercase().as_str(),
                            "type" | "seq" | "sequence"
                        ),
                    }
                })
                .collect::<Vec<_>>();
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
        }
    }
    .chars()
    .take(INSPECTOR_PREVIEW_LIMIT)
    .collect()
}

/// Format horizontal data with type-specific delta fields and bounded nesting.
pub fn inspector_preview(value: &Value, hidden_root_fields: &[String]) -> String {
    preview(value, 0, hidden_root_fields)
}

/// Shallow type or scalar label; child accessors are never evaluated.
pub fn inspector_object_label(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => {
            serde_json::to_string(value).unwrap_or_else(|_| "\"<invalid>\"".into())
        }
        Value::Array(items) => format!("Array({})", items.len()),
        Value::Object(object) => object
            .get("__class")
            .and_then(Value::as_str)
            .unwrap_or("Object")
            .to_owned(),
    }
}

/// Deterministic raw JSON. Unlike ordinary pretty printing, this refuses
/// non-finite values explicitly because session data must remain valid JSON.
pub fn raw_json(value: &Value) -> Result<String, String> {
    fn validate(value: &Value) -> Result<(), String> {
        match value {
            Value::Number(number) if number.as_f64().is_some_and(|number| !number.is_finite()) => {
                Err("non-finite number cannot be represented as JSON".into())
            }
            Value::Array(items) => items.iter().try_for_each(validate),
            Value::Object(object) => object.values().try_for_each(validate),
            _ => Ok(()),
        }
    }
    validate(value)?;
    serde_json::to_string_pretty(value).map_err(|error| error.to_string())
}

/// One table position; children immediately follow their parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorRow {
    pub key: String,
    pub parent: Option<String>,
    pub depth: usize,
    pub disclosure: Option<Disclosure>,
}

/// Disclosure default; a block lifecycle transition resets user overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disclosure {
    Open,
    Closed,
}

/// One user disclosure choice, valid only for the lifecycle state in which it was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InspectorDisclosure {
    pub state: Option<Disclosure>,
    pub collapsed: bool,
}

/// Resolve a manual choice or the block lifecycle default.
pub fn inspector_row_collapsed(
    row: &InspectorRow,
    choices: &HashMap<String, InspectorDisclosure>,
) -> bool {
    choices
        .get(&row.key)
        .filter(|choice| choice.state == row.disclosure)
        .map_or(row.disclosure == Some(Disclosure::Closed), |choice| {
            choice.collapsed
        })
}

/// Table-local hierarchy index for disclosure and virtualized sticky ancestors.
#[derive(Debug, Clone)]
pub struct InspectorTableHierarchy {
    pub rows: Vec<InspectorRow>,
    by_key: HashMap<String, usize>,
    branches: HashSet<String>,
}

impl InspectorTableHierarchy {
    /// Fold complete depth-first input according to lifecycle-aware user choices.
    pub fn new(rows: &[InspectorRow], choices: &HashMap<String, InspectorDisclosure>) -> Self {
        let mut visible = Vec::new();
        let mut hidden_depth = None;
        let mut branches = HashSet::new();
        let mut by_key = HashMap::new();
        for row in rows {
            if let Some(parent) = &row.parent {
                branches.insert(parent.clone());
            }
            if row.disclosure.is_some() {
                branches.insert(row.key.clone());
            }
            if hidden_depth.is_some_and(|depth| row.depth > depth) {
                continue;
            }
            hidden_depth = inspector_row_collapsed(row, choices).then_some(row.depth);
            by_key.insert(row.key.clone(), visible.len());
            visible.push(row.clone());
        }
        Self {
            rows: visible,
            by_key,
            branches,
        }
    }

    pub fn is_branch(&self, key: &str) -> bool {
        self.branches.contains(key)
    }

    /// Ordered visible parent headers retained above the virtual viewport.
    pub fn sticky_indexes(&self, index: usize) -> Vec<usize> {
        let mut indexes = Vec::new();
        let mut row = self.rows.get(index);
        if row.is_some_and(|row| self.is_branch(&row.key)) {
            indexes.push(index);
        }
        while let Some(parent_key) = row.and_then(|row| row.parent.as_ref()) {
            let Some(parent) = self.by_key.get(parent_key).copied() else {
                break;
            };
            indexes.push(parent);
            row = self.rows.get(parent);
        }
        indexes.reverse();
        indexes
    }
}

/// Last committed scroll geometry, measured before a source update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectorViewport {
    pub offset: f64,
    pub height: f64,
}

/// One data row in the virtual scroll layout.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectorTableItem {
    pub key: String,
    pub row_index: usize,
    pub size: f64,
}

/// View-local folding layout preserving the visible anchor.
#[derive(Debug, Clone)]
pub struct InspectorTableLayout {
    pub items: Vec<InspectorTableItem>,
    pub preserved_collapse: bool,
    pub bottom_padding: f64,
    pub scroll_offset: Option<f64>,
    hierarchy: InspectorTableHierarchy,
    minimum_extent: f64,
    row_indexes: HashMap<String, usize>,
}

impl InspectorTableLayout {
    /// Construct layout from current rows, optionally retaining a predecessor's blank area.
    pub fn new(
        rows: &[InspectorRow],
        choices: &HashMap<String, InspectorDisclosure>,
        previous: Option<&InspectorTableLayout>,
        viewport: InspectorViewport,
        anchor_key: Option<&str>,
        anchor_top: f64,
    ) -> Self {
        let hierarchy = InspectorTableHierarchy::new(rows, choices);
        let row_indexes = hierarchy
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.key.clone(), index))
            .collect::<HashMap<_, _>>();
        let items = hierarchy
            .rows
            .iter()
            .enumerate()
            .map(|(row_index, row)| InspectorTableItem {
                key: row.key.clone(),
                row_index,
                size: INSPECTOR_ROW_HEIGHT,
            })
            .collect::<Vec<_>>();
        let preserved_collapse = previous.is_some_and(|previous| {
            hierarchy.rows.len() < previous.hierarchy.rows.len()
                && hierarchy.rows.iter().any(|row| {
                    row.disclosure == Some(Disclosure::Closed)
                        && previous
                            .hierarchy
                            .rows
                            .get(
                                previous
                                    .hierarchy
                                    .by_key
                                    .get(&row.key)
                                    .copied()
                                    .unwrap_or(usize::MAX),
                            )
                            .is_some_and(|old| old.disclosure == Some(Disclosure::Open))
                })
        });
        let scroll_offset = anchor_key
            .and_then(|key| row_indexes.get(key).copied())
            .map(|index| ((index + 1) as f64 * INSPECTOR_ROW_HEIGHT - anchor_top).max(0.0))
            .or_else(|| {
                (preserved_collapse && previous.is_some())
                    .then(|| previous.expect("checked").anchor_offset(viewport.offset))
            });
        let natural = (items.len() + 1) as f64 * INSPECTOR_ROW_HEIGHT;
        let minimum = if scroll_offset.is_none() {
            previous.map_or(0.0, |layout| layout.minimum_extent)
        } else {
            scroll_offset.unwrap_or(0.0).max(0.0)
                + viewport.height.max(
                    previous.map_or(0.0, |layout| layout.minimum_extent)
                        + scroll_offset.unwrap_or(0.0)
                        - viewport.offset,
                )
        };
        let minimum_extent = if minimum > natural { minimum } else { 0.0 };
        Self {
            bottom_padding: (minimum_extent - natural).max(0.0),
            items,
            preserved_collapse,
            scroll_offset,
            hierarchy,
            minimum_extent,
            row_indexes,
        }
    }

    pub fn sticky_indexes(&self, item_index: usize) -> Vec<usize> {
        self.hierarchy.sticky_indexes(item_index)
    }

    /// Resolve each sticky level below the table header and occupied sticky rows.
    pub fn sticky_indexes_at_offset(&self, offset: f64) -> Vec<usize> {
        let mut indexes = Vec::new();
        let first = (offset / INSPECTOR_ROW_HEIGHT).floor().max(0.0) as usize;
        while indexes.len() < self.items.len() {
            let candidate = (self.items.len() - 1).min(first + indexes.len());
            let ancestors = self.sticky_indexes(candidate);
            let Some(next) = ancestors.get(indexes.len()).copied() else {
                break;
            };
            if indexes
                .iter()
                .enumerate()
                .any(|(level, index)| ancestors.get(level) != Some(index))
            {
                break;
            }
            indexes.push(next);
        }
        indexes
    }

    fn anchor_offset(&self, offset: f64) -> f64 {
        if self.items.is_empty() {
            return 0.0;
        }
        let first = (offset / INSPECTOR_ROW_HEIGHT).floor().max(0.0) as usize;
        let index = (self.items.len() - 1).min(first + self.sticky_indexes_at_offset(offset).len());
        let row = &self.items[index].key;
        if let Some(retained) = self.row_indexes.get(row) {
            return (offset + (*retained as f64 - index as f64) * INSPECTOR_ROW_HEIGHT).max(0.0);
        }
        0.0
    }
}

/// Case-insensitive containment filter; surrounding stars mean omission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorTypeFilter {
    pub query: String,
    needle: String,
}

impl InspectorTypeFilter {
    pub fn new(query: &str) -> Self {
        let query = query.trim().trim_matches('*').trim().to_owned();
        Self {
            needle: query.to_lowercase(),
            query,
        }
    }
    pub fn active(&self) -> bool {
        !self.needle.is_empty()
    }
    pub fn matches(&self, value: Option<&str>) -> bool {
        !self.active() || value.is_some_and(|value| value.to_lowercase().contains(&self.needle))
    }

    /// Retain matches plus ancestors, opening branches needed to reveal them.
    pub fn apply(
        &self,
        rows: &[InspectorRow],
        type_of: impl Fn(&str) -> Option<String>,
    ) -> (Vec<InspectorRow>, HashSet<String>) {
        if !self.active() {
            return (
                rows.to_vec(),
                rows.iter().map(|row| row.key.clone()).collect(),
            );
        }
        let matches = rows
            .iter()
            .filter(|row| self.matches(type_of(&row.key).as_deref()))
            .map(|row| row.key.clone())
            .collect::<HashSet<_>>();
        let by_key = rows
            .iter()
            .map(|row| (row.key.as_str(), row))
            .collect::<HashMap<_, _>>();
        let mut retained = matches.clone();
        for key in &matches {
            let mut parent = by_key.get(key.as_str()).and_then(|row| row.parent.clone());
            while let Some(key) = parent {
                if !retained.insert(key.clone()) {
                    break;
                }
                parent = by_key.get(key.as_str()).and_then(|row| row.parent.clone());
            }
        }
        let branches = retained
            .iter()
            .filter_map(|key| by_key.get(key.as_str()).and_then(|row| row.parent.clone()))
            .collect::<HashSet<_>>();
        let rows = rows
            .iter()
            .filter(|row| retained.contains(&row.key))
            .cloned()
            .map(|mut row| {
                row.disclosure = branches.contains(&row.key).then_some(Disclosure::Open);
                row
            })
            .collect();
        (rows, matches)
    }

    /// Distinct matching types in deterministic order.
    pub fn suggest(
        &self,
        rows: &[InspectorRow],
        type_of: impl Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        rows.iter()
            .filter_map(|row| type_of(&row.key))
            .filter(|value| self.matches(Some(value)))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

/// Raw data and compact metadata for one independently updated row.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectorRecord {
    pub record_type: String,
    pub identity: String,
    pub location: String,
    pub time: Option<u64>,
    pub value: Value,
    pub summary: Option<String>,
    pub collapsed_summary: Option<String>,
}

/// Convert arbitrary JSON metadata into the record shown by both inspector tables.
pub fn inspector_record(
    record_type: &str,
    identity: &str,
    location: &str,
    value: Value,
) -> InspectorRecord {
    let time = value.get("time").and_then(Value::as_u64);
    InspectorRecord {
        record_type: record_type.into(),
        identity: identity.into(),
        location: location.into(),
        time,
        value,
        summary: None,
        collapsed_summary: None,
    }
}

/// Narrow conversion helper used by host models that need a copyable object.
pub fn json_object(entries: impl IntoIterator<Item = (String, Value)>) -> Value {
    Value::Object(entries.into_iter().collect::<Map<_, _>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_keeps_contextual_ancestors_open() {
        let rows = vec![
            InspectorRow {
                key: "a".into(),
                parent: None,
                depth: 0,
                disclosure: Some(Disclosure::Closed),
            },
            InspectorRow {
                key: "b".into(),
                parent: Some("a".into()),
                depth: 1,
                disclosure: None,
            },
        ];
        let filter = InspectorTypeFilter::new("*message*");
        let (filtered, matches) = filter.apply(&rows, |key| (key == "b").then(|| "message".into()));
        assert!(matches.contains("b"));
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].disclosure, Some(Disclosure::Open));
    }

    #[test]
    fn preview_uses_delta_field() {
        let text = inspector_preview(
            &json!({"type":"reasoning-delta","text":"thinking","seq":2}),
            &[],
        );
        assert_eq!(text, "thinking");
    }
}
