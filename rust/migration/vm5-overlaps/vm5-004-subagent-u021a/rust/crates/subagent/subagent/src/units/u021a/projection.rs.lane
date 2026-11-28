//! Pure session projections for subagent identity and active-turn duration.

use dsh_core::events::EventEnvelope;
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u021a::descriptor::{SubagentDescriptorData, fold_subagent_descriptor};
use crate::units::u021a::projection_types::{
    SubagentActiveInterval, SubagentIdentityProjection, SubagentTimingProjection,
};

/// Fold state for a subagent's latest timing snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct TimingState {
    pub settled_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<SubagentActiveInterval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_turn_start: Option<u64>,
    pub descriptor_seen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

fn event_time(event: &EventEnvelope) -> u64 {
    event.time.max(0) as u64
}

impl TimingState {
    /// Fold turn boundaries around the child's own durable descriptor. Every
    /// descriptor resets accumulated state so a fork seed cannot retain ancestor timing.
    pub fn apply(&self, event: &EventEnvelope) -> Self {
        let time = event_time(event);
        if event.kind == "turn/start" {
            let mut next = *self;
            next.last_turn_completed = None;
            if self.descriptor_seen {
                next.active = Some(SubagentActiveInterval {
                    since: time,
                    through: time,
                });
            } else {
                next.pending_turn_start = Some(time);
            }
            return next;
        }
        if event.kind == "subagent/descriptor" {
            let active_since = self
                .active
                .map(|active| active.since)
                .or(self.pending_turn_start);
            return Self {
                descriptor_seen: true,
                settled_ms: 0,
                active: active_since.map(|since| SubagentActiveInterval {
                    since,
                    through: time,
                }),
                pending_turn_start: None,
                last_turn_completed: None,
            };
        }
        if event.kind == "turn/end" {
            if !self.descriptor_seen {
                if self.pending_turn_start.is_none() {
                    return *self;
                }
                let mut next = *self;
                next.pending_turn_start = None;
                return next;
            }
            let Some(active) = self.active else {
                return *self;
            };
            let mut next = *self;
            next.active = None;
            next.settled_ms = self
                .settled_ms
                .saturating_add(time.saturating_sub(active.since));
            next.last_turn_completed = Some(
                event
                    .data
                    .get("reason")
                    .and_then(|reason| reason.get("kind"))
                    .and_then(dsh_prelude::serde_json::Value::as_str)
                    == Some("completed"),
            );
            return next;
        }
        if let Some(active) = self.active {
            let mut next = *self;
            next.active = Some(SubagentActiveInterval {
                since: active.since,
                through: time,
            });
            return next;
        }
        *self
    }

    pub fn projection(&self) -> SubagentTimingProjection {
        SubagentTimingProjection {
            settled_ms: self.settled_ms,
            active: self.active,
            last_turn_completed: self.last_turn_completed,
        }
    }
}

/// Descriptor identity retained by the subagent projection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", deny_unknown_fields)]
pub struct IdentityState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<SubagentIdentityProjection>,
}

/// Interpret one `subagent/descriptor` event's identity; malformed payloads produce no value.
fn descriptor_identity(event: &EventEnvelope) -> Option<SubagentIdentityProjection> {
    let descriptor = fold_subagent_descriptor(std::slice::from_ref(event))
        .ok()
        .flatten()?;
    match descriptor {
        SubagentDescriptorData::OneShot(data) => Some(SubagentIdentityProjection::OneShot {
            label: data.label,
            seq: event.seq,
        }),
        SubagentDescriptorData::Continuable(data) => {
            Some(SubagentIdentityProjection::Continuable {
                label: data.label,
                seq: event.seq,
            })
        }
    }
}

impl IdentityState {
    /// Fold durable mode/label identity last-wins; malformed or unknown-version
    /// payloads reset to the serializable `null` sentinel.
    pub fn apply(&self, event: &EventEnvelope) -> Self {
        if event.kind != "subagent/descriptor" {
            return self.clone();
        }
        Self {
            identity: descriptor_identity(event),
        }
    }

    /// Wire view where no valid descriptor is `null`, never an omitted key.
    pub fn projection(&self) -> Option<SubagentIdentityProjection> {
        self.identity.clone()
    }
}

/// Fold one complete event prefix into timing state.
pub fn fold_subagent_timing(events: &[EventEnvelope]) -> TimingState {
    events
        .iter()
        .fold(TimingState::default(), |state, event| state.apply(event))
}

/// Fold one complete event prefix into identity state.
pub fn fold_subagent_identity(events: &[EventEnvelope]) -> IdentityState {
    events
        .iter()
        .fold(IdentityState::default(), |state, event| state.apply(event))
}
