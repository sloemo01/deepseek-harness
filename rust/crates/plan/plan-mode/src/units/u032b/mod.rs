//! Logged plan mode: phase state machine (`Inactive -> Planning -> AwaitingApproval -> Approved`),
//! plan markdown storage, and durable session event projection.
//!
//! Ported from `packages/plan/plan-mode/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum PlanModePhase {
    #[default]
    Inactive,
    Planning,
    AwaitingApproval,
    Approved,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PlanModeState {
    pub phase: PlanModePhase,
    pub plan_markdown: Option<String>,
    pub revision: u32,
}

impl PlanModeState {
    pub fn apply_event(&mut self, kind: &str, data: &Value) {
        match kind {
            "plan/enter" => {
                self.phase = PlanModePhase::Planning;
            }
            "plan/submit" => {
                if let Some(md) = data.get("markdown").and_then(Value::as_str) {
                    self.plan_markdown = Some(md.to_owned());
                    self.revision += 1;
                    self.phase = PlanModePhase::AwaitingApproval;
                }
            }
            "plan/approve" => {
                self.phase = PlanModePhase::Approved;
            }
            "plan/exit" => {
                self.phase = PlanModePhase::Inactive;
            }
            _ => {}
        }
    }

    /// True while mutating tools should be gated behind plan approval.
    pub fn is_read_only_phase(&self) -> bool {
        matches!(
            self.phase,
            PlanModePhase::Planning | PlanModePhase::AwaitingApproval
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn transitions_through_plan_mode_phases() {
        let mut st = PlanModeState::default();
        assert!(!st.is_read_only_phase());
        st.apply_event("plan/enter", &json!({}));
        assert!(st.is_read_only_phase());
        st.apply_event("plan/submit", &json!({ "markdown": "1. Edit\n2. Test" }));
        assert_eq!(st.phase, PlanModePhase::AwaitingApproval);
        assert_eq!(st.revision, 1);
        st.apply_event("plan/approve", &json!({}));
        assert!(!st.is_read_only_phase());
    }
}
