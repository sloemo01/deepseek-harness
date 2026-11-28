//! Control tools for continuable subagent trees: catalog projection and input waiting.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const ROOT_AGENT_NAME: &str = "root";
pub const WAIT_MIN_TIMEOUT_MS: u64 = 10_000;
pub const WAIT_MAX_TIMEOUT_MS: u64 = 3_600_000;
pub const WAIT_DEFAULT_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListAgentsStatus {
    Running,
    Inactive,
    Corrupt,
    Unsupported,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListAgentsEntry {
    pub name: String,
    pub status: ListAgentsStatus,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescendantKind {
    Continuable,
    OneShot,
    External,
    Diagnostic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescendantListEntry {
    pub id: String,
    pub path: Option<String>,
    pub label: Option<String>,
    pub kind: DescendantKind,
    pub diagnostic: Option<ListAgentsStatus>,
}

/// Project one service row exactly as model-facing discovery does. One-shot
/// and external children are traversed for descendants but omitted as targets.
pub fn project_descendant(entry: &DescendantListEntry, running: bool) -> Option<ListAgentsEntry> {
    let name = entry.path.clone().unwrap_or_else(|| entry.id.clone());
    if entry.kind == DescendantKind::Diagnostic {
        return Some(ListAgentsEntry {
            name,
            status: entry.diagnostic.unwrap_or(ListAgentsStatus::Unavailable),
            description: None,
        });
    }
    if entry.kind != DescendantKind::Continuable {
        return None;
    }
    Some(ListAgentsEntry {
        name,
        status: if running {
            ListAgentsStatus::Running
        } else {
            ListAgentsStatus::Inactive
        },
        description: entry.label.clone(),
    })
}

/// Stable text projection used by the tool output renderer.
pub fn render_list_agents(running: usize, limit: usize, agents: &[ListAgentsEntry]) -> String {
    let mut lines = vec![format!(
        "Subagent capacity: running={running}, limit={limit}"
    )];
    for entry in agents {
        let status = format!("{:?}", entry.status).to_ascii_lowercase();
        lines.push(match &entry.description {
            Some(description) => format!("{} [{status}] — {description}", entry.name),
            None => format!("{} [{status}]", entry.name),
        });
    }
    lines.join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitError {
    InvalidTimeout(String),
    Unavailable(String),
}
impl std::fmt::Display for WaitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (code, msg) = match self {
            Self::InvalidTimeout(m) => ("WAIT_INVALID_TIMEOUT", m),
            Self::Unavailable(m) => ("WAIT_UNAVAILABLE", m),
        };
        write!(f, "{code}: {msg}")
    }
}
impl std::error::Error for WaitError {}

pub fn validate_timeout_ms(timeout_ms: Option<u64>) -> Result<Duration, WaitError> {
    let value = timeout_ms.unwrap_or(WAIT_DEFAULT_TIMEOUT_MS);
    if !(WAIT_MIN_TIMEOUT_MS..=WAIT_MAX_TIMEOUT_MS).contains(&value) {
        return Err(WaitError::InvalidTimeout(
            "timeout_ms must be an integer from 10000 through 3600000".into(),
        ));
    }
    Ok(Duration::from_millis(value))
}

/// A wait ends only for input not already reported inside the same root model
/// tool call. This prevents a run_code waiting loop from spinning on input that
/// the model cannot consume until the call finishes.
pub fn has_unreported_input(pending_ids: &[String], reported_ids: &[String]) -> bool {
    pending_ids.iter().any(|id| !reported_ids.contains(id))
}

pub const LIST_AGENTS_DESCRIPTION: &str = "List your entire subagent tree: the root agent and all reachable continuable descendants, including yourself. Shared capacity reports running/limit; do not spawn more agents when capacity is limited. Rows carry names, descriptions, and status. A descendant's name is its path from the root, such as reviewer/checker. You can message any other agent in the subagent tree. running means it is working; inactive means no turn is executing; it does not indicate task completion, success, or failure. corrupt, unsupported, or unavailable means this row's own descendants could not be read; the row itself is still a member you can message. While you remain active, you will be notified when a direct child finishes; there is no need to keep checking its status. Use send_message to continue the conversation.";
pub const WAIT_AGENT_DESCRIPTION: &str = "Wait for input at your next step, including agent messages, completion notifications, and user steering. Returns immediately if new input is pending. `timedOut: false` means new input is pending. Pending input is delivered to the model after code execution finishes.";

pub fn wait_output_schema() -> Value {
    serde_json::json!({"type":"object","additionalProperties":false,"properties":{"timedOut":{"type":"boolean","required":true}}})
}
