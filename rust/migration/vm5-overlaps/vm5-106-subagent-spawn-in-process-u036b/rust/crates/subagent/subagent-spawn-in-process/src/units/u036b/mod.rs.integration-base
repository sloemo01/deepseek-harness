//! In-process SPAWN subagent provider semantics.
//!
//! A spawn child starts with a fresh session, system prompt, and preset-owned
//! composition. It intentionally contributes no parent-context seed.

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
    "spawn".into()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContinuableCreateSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seed: Vec<SessionEvent>,
}

pub struct SpawnInProcessProvider {
    pub name: String,
}

impl SpawnInProcessProvider {
    pub const CAPABILITIES: SubagentCapabilities = SubagentCapabilities {
        agent_options: true,
        agent_preset: true,
        output_schema: true,
        depth_limit: true,
    };
    pub const INHERITS_PARENT_CONTEXT: bool = false;

    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    /// Spawn contributes no seed; continuation management owns later operations.
    pub fn prepare_continuable() -> ContinuableCreateSpec {
        ContinuableCreateSpec::default()
    }
}

pub fn provider_from_config(config: Config) -> SpawnInProcessProvider {
    SpawnInProcessProvider::new(config.provider_name)
}
