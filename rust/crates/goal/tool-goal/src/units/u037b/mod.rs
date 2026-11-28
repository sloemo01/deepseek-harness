//! `goal` tool contract: progress reporting, completion, and failure signaling.
//!
//! Ported from `packages/goal/tool-goal/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const TOOL_GOAL_NAME: &str = "goal_update";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    tag = "action",
    rename_all = "kebab-case"
)]
pub enum GoalToolAction {
    Progress { note: String },
    Complete { summary: String },
    Fail { reason: String },
}

pub fn validate_goal_tool_action(action: &GoalToolAction) -> Result<(), String> {
    let text = match action {
        GoalToolAction::Progress { note } => note,
        GoalToolAction::Complete { summary } => summary,
        GoalToolAction::Fail { reason } => reason,
    };
    if text.trim().is_empty() {
        return Err("goal tool message must be nonempty".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_nonempty_goal_action() {
        assert!(
            validate_goal_tool_action(&GoalToolAction::Complete {
                summary: "Done".into()
            })
            .is_ok()
        );
        assert!(
            validate_goal_tool_action(&GoalToolAction::Fail {
                reason: "  ".into()
            })
            .is_err()
        );
    }
}
