//! Client-safe agent-preset payloads and remote error detail shapes.

use dsh_prelude::serde_json::{Value, json};

/// One declared preset as a client reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresetRow {
    pub id: String,
    pub is_default: bool,
    pub name: Option<String>,
    pub description: Option<String>,
    pub broken: Option<String>,
}

/// The roster one deployment currently supplies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentPresetRoster {
    pub presets: Vec<AgentPresetRow>,
}

/// One preset's declared composition, rendered for reading.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresetDocument {
    pub agent_preset: String,
    pub content: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

/// Stable remote error codes owned by this domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentPresetErrorCode {
    NotFound,
    Invalid,
    Locked,
}

impl AgentPresetErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotFound => "agent-preset/not-found",
            Self::Invalid => "agent-preset/invalid",
            Self::Locked => "agent-preset/locked",
        }
    }
}

/// Structured remote failure with the exact code/details families.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresetRemoteError {
    pub code: AgentPresetErrorCode,
    pub message: String,
    pub details: Value,
}

impl AgentPresetRemoteError {
    pub fn not_found(agent_preset: &str, available: &[String]) -> Self {
        Self {
            code: AgentPresetErrorCode::NotFound,
            message: format!("Unknown agent preset: {agent_preset}"),
            details: json!({"agentPreset":agent_preset,"available":available}),
        }
    }

    pub fn invalid(agent_preset: &str, reason: &str) -> Self {
        Self {
            code: AgentPresetErrorCode::Invalid,
            message: reason.to_owned(),
            details: json!({"agentPreset":agent_preset,"reason":reason}),
        }
    }

    pub fn locked(session_id: &str, agent_preset: &str) -> Self {
        Self {
            code: AgentPresetErrorCode::Locked,
            message: "This session has already started".to_owned(),
            details: json!({"sessionId":session_id,"agentPreset":agent_preset}),
        }
    }
}

impl std::fmt::Display for AgentPresetRemoteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for AgentPresetRemoteError {}

/// Current Session preset projection state.
pub type AgentPresetProjectionState = Option<String>;

/// Initialize from the immutable creation header.
pub fn projection_init(header_agent_preset: Option<&str>) -> AgentPresetProjectionState {
    header_agent_preset.map(str::to_owned)
}

/// Advance the projection for one durable event. Unknown and unrelated events
/// leave state untouched; `agent-preset/selected` replaces it.
pub fn projection_apply(
    state: AgentPresetProjectionState,
    event_type: &str,
    event_data: &Value,
) -> AgentPresetProjectionState {
    if event_type != "agent-preset/selected" {
        return state;
    }
    event_data
        .get("agentPreset")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or(state)
}

/// Projection metadata mirrored from the TypeScript definition.
pub const PROJECTION_KEY: &str = "agentPreset";
pub const PROJECTION_STATE_VERSION: u32 = 1;
