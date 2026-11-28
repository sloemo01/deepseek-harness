//! Reasoning-effort invariants shared by the row editor and its validation.

use dsh_ui_prelude::serde_json::{Value, json};

use crate::units::u155b::EffortEntries;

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
