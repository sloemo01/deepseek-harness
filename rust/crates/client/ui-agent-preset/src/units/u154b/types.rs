//! Wire payloads of the agent-preset Remote and settings namespaces
//! (`dsh-agent-preset-registry/types`), serialized with the original camelCase keys.

use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;

/// Opaque Session id (`SessionId` brand).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", transparent)]
pub struct SessionId(pub String);

impl SessionId {
    /// Borrow the wire string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One declared preset as a client reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct AgentPresetRow {
    /// Stable identifier; also the label's fallback.
    pub id: String,
    /// Whether a session naming no preset composes this one.
    pub is_default: bool,
    /// Display name the preset published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One sentence on what this preset is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Why this preset cannot compose a session; absent when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
}

/// The roster one deployment currently supplies (`agentPresets.list`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct AgentPresetRoster {
    /// Every current declaration, including activation failures.
    pub presets: Vec<AgentPresetRow>,
}

/// One preset's declared composition (`agentPresets.read`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct AgentPresetDocument {
    /// The preset the composition belongs to.
    pub agent_preset: String,
    /// The declared child plugin list as entry-list YAML, `!!js` included.
    pub content: String,
    /// Display name the preset published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One sentence on what this preset is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One selectable preset (`AgentPresetOption`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct AgentPresetOption {
    /// Preset id, written to Settings and the label's fallback.
    pub id: String,
    /// Display name the preset published, absent when it published none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One sentence on what the preset is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl AgentPresetOption {
    /// An option carrying only its id.
    pub fn bare(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: None,
            description: None,
        }
    }
}

/// A Remote refusal (`RemoteError`): code, message and typed details.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct RemoteError {
    /// Discriminant such as `gateway/invocation-unavailable` or `agent-preset/locked`.
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// `RemoteErrorDetailsMap[code]`; `{}` when the code carries none.
    #[serde(default)]
    pub details: Value,
}

impl RemoteError {
    /// A refusal with empty details.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: Value::Object(Default::default()),
        }
    }
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RemoteError {}

/// Remote call result: `{ ok: true, value }` or `{ ok: false, error }`. A
/// transport failure (a rejected promise in the original) is reported as an
/// `Err` too; its message is what every surface shows.
pub type RemoteResult<T> = Result<T, RemoteError>;

/// Code that marks an optional Remote namespace as absent.
pub const INVOCATION_UNAVAILABLE: &str = "gateway/invocation-unavailable";

/// Status of a settings config form (`ConfigFormSnapshot.status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormStatus {
    Loading,
    Ready,
    Unavailable,
}

/// The parts of the `agent-preset-registry` config form the default
/// correction reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetFormSnapshot {
    /// Form status.
    pub status: ConfigFormStatus,
    /// Whether the Host accepts writes to the namespace.
    pub writable: bool,
    /// Accepted document revision, absent before the first accepted document.
    pub revision: Option<u64>,
}
