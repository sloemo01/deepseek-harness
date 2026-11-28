use dsh_ui_prelude::serde::{Serialize, Serializer, ser::SerializeMap};
use dsh_ui_prelude::serde_json::{Map, Value, json};
use std::collections::HashSet;

/// An ordered reasoning-effort record. Unrecognized keys and malformed values stay in the draft.
pub type EffortEntries = Vec<(String, Value)>;

/// A model row retains fields outside the editor. If present, ordered effort entries override
/// the corresponding field in `fields`; integrations must capture object entry order on read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelDraft {
    pub fields: Map<String, Value>,
    pub efforts: Option<EffortEntries>,
}

impl Serialize for ModelDraft {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Ordered<'a>(&'a EffortEntries);
        impl Serialize for Ordered<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(self.0.len()))?;
                for (key, value) in self.0 {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
        let mut out = serializer.serialize_map(None)?;
        for (key, value) in &self.fields {
            if key != "reasoningEfforts" || self.efforts.is_none() {
                out.serialize_entry(key, value)?;
            }
        }
        if let Some(entries) = &self.efforts {
            out.serialize_entry("reasoningEfforts", &Ordered(entries))?;
        }
        out.end()
    }
}

impl ModelDraft {
    pub(crate) fn blank() -> Self {
        let mut model = Self::default();
        model.set("id", Some(json!("")));
        model
    }

    /// Set or unset a curated field without rewriting the rest of the model.
    pub fn set(&mut self, field: &str, value: Option<Value>) {
        if let Some(value) = value {
            self.fields.insert(field.into(), value);
        } else {
            self.fields.remove(field);
        }
    }

    /// The declared levels, including an explicitly empty or null record.
    pub fn reasoning(&self) -> Option<EffortEntries> {
        self.efforts
            .clone()
            .or_else(|| match self.fields.get("reasoningEfforts") {
                Some(Value::Null) => Some(Vec::new()),
                Some(Value::Object(entries)) => Some(
                    entries
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
                _ => None,
            })
    }

    /// Inherit, or replace the ordered effort record.
    pub fn set_reasoning(&mut self, entries: Option<EffortEntries>) {
        self.fields.remove("reasoningEfforts");
        self.efforts = entries;
    }
}

/// Blank inherits; invalid text produces NaN and is retained in the view until corrected.
pub fn parse_capacity(input: &str) -> Option<f64> {
    let input = super::copy::js_trim(input);
    if input.is_empty() {
        return None;
    }
    let (number, scale) = match input.as_bytes().last() {
        Some(b'k' | b'K') => (&input[..input.len() - 1], 1_000.0),
        Some(b'm' | b'M') => (&input[..input.len() - 1], 1_000_000.0),
        _ => (input, 1.0),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if !number
        .split_once('.')
        .map_or_else(|| digits(number), |(a, b)| digits(a) && digits(b))
    {
        return Some(f64::NAN);
    }
    let value = number.parse::<f64>().unwrap_or(f64::NAN) * scale;
    let rounded = value.round();
    Some(if (value - rounded).abs() < 1e-6 {
        rounded
    } else {
        value
    })
}

/// Display an integral capacity using K/M only for exact multiples.
pub fn format_capacity(value: f64) -> String {
    if value > 0.0 && value.fract() == 0.0 {
        for (scale, suffix) in [(1_000_000.0, "M"), (1_000.0, "K")] {
            if value % scale == 0.0 {
                return format!("{}{suffix}", value / scale);
            }
        }
    }
    value.to_string()
}

/// First model validation error, in model-array and field order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFailure {
    pub index: usize,
    pub key: &'static str,
}

pub fn validate_models(models: &[ModelDraft]) -> Option<ModelFailure> {
    let mut seen = HashSet::new();
    for (index, model) in models.iter().enumerate() {
        let id = model
            .fields
            .get("id")
            .and_then(Value::as_str)
            .map(super::copy::js_trim);
        let key = match id {
            None | Some("") => "modelIdRequired",
            Some(id) if !seen.insert(id) => "modelIdDuplicate",
            _ if model
                .fields
                .get("name")
                .is_some_and(|name| name.as_str().is_none_or(str::is_empty)) =>
            {
                "modelNameInvalid"
            }
            _ if invalid_capacity(model.fields.get("contextWindow")) => "modelContextInvalid",
            _ if invalid_capacity(model.fields.get("maxTokens")) => "modelMaxTokensInvalid",
            _ => continue,
        };
        return Some(ModelFailure { index, key });
    }
    None
}

fn invalid_capacity(value: Option<&Value>) -> bool {
    value.is_some_and(|value| value.as_f64().is_none_or(|n| n <= 0.0 || n.fract() != 0.0))
}

/// Select the field address used by the native or pi-ai model adapter.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InputField {
    DeepSeek,
    PiAi,
}

impl InputField {
    fn key(self) -> &'static str {
        match self {
            Self::DeepSeek => "inputModalities",
            Self::PiAi => "input",
        }
    }

    /// Return effective modalities without materializing an override.
    pub fn selected(self, row: &ModelDraft, fallback: Option<&[String]>) -> Vec<Value> {
        row.fields
            .get(self.key())
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                fallback.map_or_else(
                    || vec![json!("text")],
                    |f| f.iter().map(|s| json!(s)).collect(),
                )
            })
    }

    /// Update in UI order; the last selected modality is not deselectable.
    pub fn set(
        self,
        row: &mut ModelDraft,
        fallback: Option<&[String]>,
        modality: &str,
        checked: bool,
    ) {
        let effective = self.selected(row, fallback);
        if !checked && effective.len() == 1 && effective.iter().any(|v| v == modality) {
            return;
        }
        let selected: Vec<Value> = ["text", "image"]
            .into_iter()
            .filter(|value| {
                if *value == modality {
                    checked
                } else {
                    effective.iter().any(|v| v == *value)
                }
            })
            .map(|value| json!(value))
            .collect();
        if self == Self::DeepSeek && !selected.iter().any(|value| value == "image") {
            row.fields.remove("imagePixelBudget");
            row.fields.remove("imageTargetBytes");
        }
        row.set(self.key(), Some(Value::Array(selected)));
    }
}

pub(crate) fn default_effort(level: &str) -> Value {
    if level == "off" {
        Value::Null
    } else {
        json!(level)
    }
}

pub(crate) fn accepts_effort(level: &str, value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty()) || (value.is_null() && level == "off")
}

pub(crate) fn effort_failure(
    entries: &EffortEntries,
    only: Option<&[String]>,
) -> Option<&'static str> {
    if only.is_some_and(|levels| {
        entries
            .iter()
            .any(|(level, wire)| !levels.contains(level) || wire != level.as_str())
    }) {
        Some("modelReasoningLevelsOnly")
    } else if entries
        .iter()
        .any(|(level, wire)| !accepts_effort(level, wire))
    {
        Some("modelReasoningValueRequired")
    } else if entries.iter().all(|(level, _)| level == "off") {
        Some("modelReasoningNeedsLevel")
    } else {
        None
    }
}

/// Validate fixed-name protocols before generic value and missing-level checks.
pub fn validate_reasoning(models: &[ModelDraft], only: Option<&[String]>) -> Option<ModelFailure> {
    models.iter().enumerate().find_map(|(index, model)| {
        effort_failure(&model.reasoning()?, only).map(|key| ModelFailure { index, key })
    })
}

/// Switch on with the supported subset of the common levels, in oracle order.
pub fn initial_efforts(levels: &[String]) -> EffortEntries {
    ["off", "low", "medium", "high"]
        .into_iter()
        .filter(|level| levels.iter().any(|v| v == level))
        .map(|level| (level.into(), default_effort(level)))
        .collect()
}

/// Offer unused choices while preserving an unknown level in the row that declares it.
pub fn effort_choices(entries: &EffortEntries, levels: &[String], current: &str) -> Vec<String> {
    (!levels.iter().any(|level| level == current))
        .then(|| current.to_owned())
        .into_iter()
        .chain(
            levels
                .iter()
                .filter(|choice| {
                    choice.as_str() == current || !entries.iter().any(|(used, _)| used == *choice)
                })
                .cloned(),
        )
        .collect()
}

/// Add the next available level above the current highest, wrapping to the first unused.
pub fn append_effort(entries: &mut EffortEntries, levels: &[String]) {
    let used = |level: &String| entries.iter().any(|(entry, _)| entry == level);
    let start = levels.iter().rposition(used).map_or(0, |i| i + 1);
    if let Some(level) = levels[start..]
        .iter()
        .chain(&levels[..start])
        .find(|level| !used(level))
    {
        entries.push((level.clone(), default_effort(level)));
    }
}

/// Change level in place, carrying only custom wire values between two thinking levels.
pub fn change_effort(entries: &mut EffortEntries, index: usize, to: String, fixed: bool) {
    if let Some((from, wire)) = entries.get_mut(index) {
        let carry = !fixed
            && from != "off"
            && to != "off"
            && wire
                .as_str()
                .is_some_and(|value| !value.is_empty() && value != from);
        if !carry {
            *wire = default_effort(&to);
        }
        *from = to;
    }
}
