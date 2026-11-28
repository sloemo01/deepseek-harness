//! Session/UI projection for child-agent lifecycle and assistant output.

use super::types::{SubagentLifecycle, SubagentState};
use serde_json::{Value, json};

/// Stable projection envelope consumed by native UI and SDK lanes.
pub fn project_subagent_state(state: &SubagentState) -> Value {
    json!({
        "id": state.descriptor.id,
        "name": state.descriptor.name,
        "parentAgent": state.descriptor.parent_agent,
        "parentSession": state.descriptor.parent_session,
        "childSession": state.descriptor.child_session,
        "depth": state.descriptor.depth,
        "goal": state.descriptor.goal,
        "preset": state.descriptor.preset,
        "lifecycle": match state.lifecycle {
            SubagentLifecycle::Starting=>"starting", SubagentLifecycle::Running=>"running", SubagentLifecycle::Paused=>"paused",
            SubagentLifecycle::Completed=>"completed", SubagentLifecycle::Failed=>"failed", SubagentLifecycle::Cancelled=>"cancelled", SubagentLifecycle::Archived=>"archived",
        },
        "createdAt": state.descriptor.created_at,
        "updatedAt": state.updated_at,
        "result": state.result,
        "error": state.error,
    })
}

pub fn project_subagent_list(states: &[SubagentState]) -> Vec<Value> {
    states.iter().map(project_subagent_state).collect()
}

/// Model-visible parent notification after a terminal child result commits.
pub fn child_completion_message(state: &SubagentState) -> String {
    let name = &state.descriptor.name;
    match state.lifecycle {
        SubagentLifecycle::Completed => format!("Subagent {name} completed."),
        SubagentLifecycle::Cancelled => format!("Subagent {name} was cancelled."),
        SubagentLifecycle::Failed => format!(
            "Subagent {name} failed: {}",
            state
                .error
                .as_ref()
                .map(|e| e.message.as_str())
                .unwrap_or("unknown error")
        ),
        _ => format!("Subagent {name} is {:?}.", state.lifecycle),
    }
}
