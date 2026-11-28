//! Session goal model and durable event projection (`goal/set`, `goal/progress`, `goal/end`).
//!
//! Ported from `packages/goal/goal/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum GoalStatus {
    Active,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalState {
    pub id: String,
    pub objective: String,
    pub status: GoalStatus,
    pub round: u32,
    pub max_rounds: u32,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionGoalProjection {
    pub active_goal: Option<GoalState>,
    pub history: Vec<GoalState>,
}

impl SessionGoalProjection {
    pub fn apply_event(&mut self, kind: &str, data: &Value) {
        match kind {
            "goal/set" => {
                if let Some(prev) = self.active_goal.take() {
                    self.history.push(prev);
                }
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("goal-1")
                    .to_owned();
                let objective = data
                    .get("objective")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let max_rounds = data.get("maxRounds").and_then(Value::as_u64).unwrap_or(10) as u32;
                self.active_goal = Some(GoalState {
                    id,
                    objective,
                    status: GoalStatus::Active,
                    round: 0,
                    max_rounds,
                    notes: Vec::new(),
                });
            }
            "goal/progress" => {
                if let Some(g) = self.active_goal.as_mut() {
                    g.round += 1;
                    if let Some(note) = data.get("note").and_then(Value::as_str) {
                        g.notes.push(note.to_owned());
                    }
                }
            }
            "goal/end" => {
                if let Some(mut g) = self.active_goal.take() {
                    g.status = match data.get("status").and_then(Value::as_str) {
                        Some("completed") => GoalStatus::Completed,
                        Some("failed") => GoalStatus::Failed,
                        _ => GoalStatus::Cancelled,
                    };
                    self.history.push(g);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn projects_goal_lifecycle() {
        let mut proj = SessionGoalProjection::default();
        proj.apply_event(
            "goal/set",
            &json!({ "id": "g1", "objective": "Ship v1", "maxRounds": 3 }),
        );
        proj.apply_event("goal/progress", &json!({ "note": "step 1 done" }));
        assert_eq!(proj.active_goal.as_ref().unwrap().round, 1);
        proj.apply_event("goal/end", &json!({ "status": "completed" }));
        assert!(proj.active_goal.is_none());
        assert_eq!(proj.history[0].status, GoalStatus::Completed);
    }
}
