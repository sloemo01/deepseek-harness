//! Pure session projections for subagent identity and active-turn duration.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

use super::projection_types::{
    SubagentActiveTiming, SubagentIdentityProjection, SubagentTimingProjection,
};
use super::types::SessionEvent;

pub const SUBAGENT_DESCRIPTOR_VERSION: u64 = 3;

/// Versioned durable descriptor payload, retained losslessly after validation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "mode")]
pub enum SubagentDescriptorData {
    #[serde(rename = "one-shot")]
    OneShot {
        version: u64,
        provider: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    #[serde(rename = "continuable")]
    Continuable {
        version: u64,
        provider: String,
        label: String,
        #[serde(rename = "agentProvider", skip_serializing_if = "Option::is_none")]
        agent_provider: Option<String>,
        #[serde(rename = "agentModel", skip_serializing_if = "Option::is_none")]
        agent_model: Option<String>,
        #[serde(
            rename = "agentReasoningEffort",
            skip_serializing_if = "Option::is_none"
        )]
        agent_reasoning_effort: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        persona: Option<String>,
        #[serde(rename = "toolFilter", skip_serializing_if = "Option::is_none")]
        tool_filter: Option<Value>,
    },
}

impl SubagentDescriptorData {
    pub fn provider(&self) -> &str {
        match self {
            Self::OneShot { provider, .. } | Self::Continuable { provider, .. } => provider,
        }
    }
    pub fn label(&self) -> Option<&str> {
        match self {
            Self::OneShot { label, .. } => label.as_deref(),
            Self::Continuable { label, .. } => Some(label),
        }
    }
}

fn record<'a>(
    value: &'a Value,
    message: &str,
) -> Result<&'a serde_json::Map<String, Value>, String> {
    value.as_object().ok_or_else(|| message.to_owned())
}

fn optional_string(
    record: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match record.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        _ => Err(format!(
            "persisted subagent descriptor {key} must be a string"
        )),
    }
}

fn validate_tool_filter(value: &Value) -> Result<(), String> {
    let object = record(
        value,
        "persisted subagent descriptor toolFilter must be an object",
    )?;
    for key in object.keys() {
        if key != "allow" && key != "deny" {
            return Err(format!(
                "persisted subagent descriptor toolFilter has unknown field \"{key}\""
            ));
        }
    }
    let mut present = false;
    for key in ["allow", "deny"] {
        if let Some(value) = object.get(key) {
            present = true;
            let valid = value
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string));
            if !valid {
                return Err(format!(
                    "persisted subagent descriptor toolFilter.{key} must be an array of strings"
                ));
            }
        }
    }
    if !present {
        return Err(
            "persisted subagent descriptor toolFilter must declare allow and/or deny".into(),
        );
    }
    Ok(())
}

/// Validate one persisted descriptor payload. `Ok(None)` means a different
/// version; schema violations of the current version are errors.
pub fn parse_subagent_descriptor(value: &Value) -> Result<Option<SubagentDescriptorData>, String> {
    let object = record(
        value,
        "persisted subagent descriptor payload must be an object",
    )?;
    let version = object
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| "persisted subagent descriptor version must be a number".to_owned())?;
    if version != SUBAGENT_DESCRIPTOR_VERSION {
        return Ok(None);
    }
    let mode = object.get("mode").and_then(Value::as_str).ok_or_else(|| {
        "persisted subagent descriptor mode must be \"one-shot\" or \"continuable\"".to_owned()
    })?;
    let base = ["version", "mode", "provider", "label"];
    let extra = [
        "agentProvider",
        "agentModel",
        "agentReasoningEffort",
        "persona",
        "toolFilter",
    ];
    for key in object.keys() {
        let known = base.contains(&key.as_str())
            || (mode == "continuable" && extra.contains(&key.as_str()));
        if !known {
            return Err(format!(
                "persisted subagent descriptor payload has unknown field \"{key}\""
            ));
        }
    }
    let provider = object
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| "persisted subagent descriptor provider must be a string".to_owned())?
        .to_owned();
    match mode {
        "one-shot" => Ok(Some(SubagentDescriptorData::OneShot {
            version,
            provider,
            label: optional_string(object, "label")?,
        })),
        "continuable" => {
            let label = object
                .get("label")
                .and_then(Value::as_str)
                .ok_or_else(|| "persisted subagent descriptor label must be a string".to_owned())?
                .to_owned();
            if let Some(filter) = object.get("toolFilter") {
                validate_tool_filter(filter)?;
            }
            Ok(Some(SubagentDescriptorData::Continuable {
                version,
                provider,
                label,
                agent_provider: optional_string(object, "agentProvider")?,
                agent_model: optional_string(object, "agentModel")?,
                agent_reasoning_effort: optional_string(object, "agentReasoningEffort")?,
                persona: optional_string(object, "persona")?,
                tool_filter: object.get("toolFilter").cloned(),
            }))
        }
        _ => {
            Err("persisted subagent descriptor mode must be \"one-shot\" or \"continuable\"".into())
        }
    }
}

/// Fold a persisted child log to its first supported descriptor.
pub fn fold_subagent_descriptor(
    events: &[SessionEvent],
) -> Result<Option<SubagentDescriptorData>, String> {
    let Some(event) = events
        .iter()
        .find(|event| event.kind == "subagent/descriptor")
    else {
        return Ok(None);
    };
    parse_subagent_descriptor(&event.data)
}

/// Fold state for a subagent's latest timing snapshot.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct TimingState {
    pub settled_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<SubagentActiveTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_turn_start: Option<i64>,
    pub descriptor_seen: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_turn_completed: Option<bool>,
}

impl Default for TimingState {
    fn default() -> Self {
        Self {
            settled_ms: 0,
            active: None,
            pending_turn_start: None,
            descriptor_seen: false,
            last_turn_completed: None,
        }
    }
}

fn turn_end_completed(data: &Value) -> bool {
    data.pointer("/reason/kind").and_then(Value::as_str) == Some("completed")
}

/// Exact `subagentTiming` fold transition.
pub fn apply_timing_event(state: TimingState, event: &SessionEvent) -> TimingState {
    match event.kind.as_str() {
        "turn/start" => {
            let mut next = state;
            next.last_turn_completed = None;
            if state.descriptor_seen {
                next.active = Some(SubagentActiveTiming {
                    since: event.time,
                    through: event.time,
                });
            } else {
                next.pending_turn_start = Some(event.time);
            }
            next
        }
        "subagent/descriptor" => {
            let active_since = state
                .active
                .map(|active| active.since)
                .or(state.pending_turn_start);
            TimingState {
                settled_ms: 0,
                active: active_since.map(|since| SubagentActiveTiming {
                    since,
                    through: event.time,
                }),
                pending_turn_start: None,
                descriptor_seen: true,
                last_turn_completed: None,
            }
        }
        "turn/end" => {
            if !state.descriptor_seen {
                let mut next = state;
                next.pending_turn_start = None;
                return next;
            }
            let Some(active) = state.active else {
                return state;
            };
            TimingState {
                settled_ms: state.settled_ms + (event.time - active.since).max(0),
                active: None,
                pending_turn_start: state.pending_turn_start,
                descriptor_seen: true,
                last_turn_completed: Some(turn_end_completed(&event.data)),
            }
        }
        _ => {
            let mut next = state;
            if let Some(mut active) = next.active {
                active.through = event.time;
                next.active = Some(active);
            }
            next
        }
    }
}

/// Fold an event suffix into the internal timing state.
pub fn fold_timing_state(events: &[SessionEvent]) -> TimingState {
    events
        .iter()
        .fold(TimingState::default(), apply_timing_event)
}

/// Public serializable timing projection (`wire.view` in the oracle).
pub fn timing_projection_view(state: TimingState) -> SubagentTimingProjection {
    SubagentTimingProjection {
        settled_ms: state.settled_ms,
        active: state.active,
        last_turn_completed: state.last_turn_completed,
    }
}

/// Fold state for descriptor identity.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct IdentityState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<SubagentIdentityProjection>,
}

/// Interpret one descriptor event's identity; malformed payloads yield no value.
pub fn descriptor_identity(event: &SessionEvent) -> Option<SubagentIdentityProjection> {
    if event.kind != "subagent/descriptor" {
        return None;
    }
    let descriptor = fold_subagent_descriptor(std::slice::from_ref(event))
        .ok()
        .flatten()?;
    match descriptor {
        SubagentDescriptorData::OneShot { label, .. } => {
            Some(SubagentIdentityProjection::OneShot {
                label,
                seq: event.seq,
            })
        }
        SubagentDescriptorData::Continuable { label, .. } => {
            Some(SubagentIdentityProjection::Continuable {
                label,
                seq: event.seq,
            })
        }
    }
}

/// Last-wins identity fold; invalid current payloads reset to no identity.
pub fn apply_identity_event(state: IdentityState, event: &SessionEvent) -> IdentityState {
    if event.kind != "subagent/descriptor" {
        return state;
    }
    IdentityState {
        identity: descriptor_identity(event),
    }
}

pub fn fold_identity_state(events: &[SessionEvent]) -> IdentityState {
    events
        .iter()
        .fold(IdentityState::default(), apply_identity_event)
}

/// Public serializable identity projection. `None` is the lossless JSON `null` sentinel.
pub fn identity_projection_view(state: &IdentityState) -> Option<SubagentIdentityProjection> {
    state.identity.clone()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ev(seq: u64, time: i64, kind: &str, data: Value) -> SessionEvent {
        SessionEvent::new(seq, time, kind, data)
    }

    #[test]
    fn timing_resets_at_descriptor_and_accumulates_completed_turns() {
        let events = vec![
            ev(0, 10, "turn/start", json!({"turn": 1})),
            ev(
                1,
                20,
                "subagent/descriptor",
                json!({"version":3,"mode":"continuable","provider":"spawn","label":"x"}),
            ),
            ev(
                2,
                30,
                "turn/end",
                json!({"turn":1,"reason":{"kind":"completed"}}),
            ),
            ev(3, 40, "turn/start", json!({"turn": 2})),
            ev(4, 50, "tool/call", json!({})),
            ev(
                5,
                70,
                "turn/end",
                json!({"turn":2,"reason":{"kind":"error"}}),
            ),
        ];
        let view = timing_projection_view(fold_timing_state(&events));
        assert_eq!(view.settled_ms, 40);
        assert_eq!(view.last_turn_completed, Some(false));
        assert_eq!(view.active, None);
    }

    #[test]
    fn identity_is_last_wins_and_invalid_resets() {
        let valid = json!({"version":3,"mode":"continuable","provider":"spawn","label":"x"});
        let invalid = json!({"version":3,"mode":"continuable","provider":"spawn"});
        let events = vec![
            ev(1, 0, "subagent/descriptor", valid),
            ev(2, 0, "subagent/descriptor", invalid),
        ];
        assert_eq!(fold_identity_state(&events).identity, None);
    }

    #[test]
    fn unsupported_descriptor_version_is_absent_not_corrupt() {
        let event = ev(
            1,
            0,
            "subagent/descriptor",
            json!({"version":2,"mode":"continuable","provider":"p","label":"x"}),
        );
        assert_eq!(fold_subagent_descriptor(&[event]).unwrap(), None);
    }
}
