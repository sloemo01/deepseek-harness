//! In-process FORK subagent provider semantics.
//!
//! A fork child is seeded once with the parent session's balanced completed-turn
//! prefix. The captured seed becomes part of the child's own durable transcript;
//! later parent progress is deliberately not re-read.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentCapabilities {
    pub agent_options: bool,
    pub agent_preset: bool,
    pub output_schema: bool,
    pub depth_limit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionEvent {
    pub seq: u32,
    #[serde(rename = "type")]
    pub type_name: String,
    #[serde(flatten)]
    pub data: Value,
}

/// Balanced completed-turn prefix of a parent session log. Live sequence numbers
/// equal dense indexes, so slicing through the final `turn/end` remains a valid seed.
pub fn completed_turn_prefix(events: &[SessionEvent]) -> Vec<SessionEvent> {
    let Some(last_end) = events
        .iter()
        .rposition(|event| event.type_name == "turn/end")
    else {
        return Vec::new();
    };
    events[..=last_end].to_vec()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_provider_name")]
    pub provider_name: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            provider_name: default_provider_name(),
        }
    }
}
fn default_provider_name() -> String {
    "fork".into()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContinuableCreateSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seed: Vec<SessionEvent>,
}

pub struct ForkInProcessProvider {
    pub name: String,
}

impl ForkInProcessProvider {
    pub const CAPABILITIES: SubagentCapabilities = SubagentCapabilities {
        agent_options: true,
        agent_preset: false,
        output_schema: true,
        depth_limit: true,
    };
    pub const INHERITS_PARENT_CONTEXT: bool = true;

    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    /// Capture the creation-time seed exactly once. Empty means a fresh child.
    pub fn prepare_continuable(parent_events: &[SessionEvent]) -> ContinuableCreateSpec {
        ContinuableCreateSpec {
            seed: completed_turn_prefix(parent_events),
        }
    }
}

pub fn provider_from_config(config: Config) -> ForkInProcessProvider {
    ForkInProcessProvider::new(config.provider_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn ev(seq: u32, ty: &str) -> SessionEvent {
        SessionEvent {
            seq,
            type_name: ty.into(),
            data: json!({}),
        }
    }
    #[test]
    fn prefix_stops_after_last_balanced_turn() {
        let events = vec![ev(0, "user/message"), ev(1, "turn/end"), ev(2, "tool/call")];
        let prefix = completed_turn_prefix(&events);
        assert_eq!(prefix.len(), 2);
    }
}
