//! Bounded multi-round goal driver: evaluates whether another autonomous follow-up round
//! should be scheduled for an active goal.
//!
//! Ported from `packages/goal/goal-round-driver/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalRoundPolicy {
    pub max_rounds: u32,
    pub stop_on_error: bool,
}

impl Default for GoalRoundPolicy {
    fn default() -> Self {
        Self {
            max_rounds: 8,
            stop_on_error: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextRoundDecision {
    Continue { next_round: u32 },
    StopCompleted,
    StopBudgetExhausted,
    StopAborted,
}

pub fn decide_next_goal_round(
    policy: &GoalRoundPolicy,
    completed_rounds: u32,
    goal_completed: bool,
    turn_aborted_or_errored: bool,
) -> NextRoundDecision {
    if goal_completed {
        return NextRoundDecision::StopCompleted;
    }
    if turn_aborted_or_errored && policy.stop_on_error {
        return NextRoundDecision::StopAborted;
    }
    if completed_rounds >= policy.max_rounds {
        return NextRoundDecision::StopBudgetExhausted;
    }
    NextRoundDecision::Continue {
        next_round: completed_rounds + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_round_budget_and_completion() {
        let p = GoalRoundPolicy {
            max_rounds: 2,
            stop_on_error: true,
        };
        assert_eq!(
            decide_next_goal_round(&p, 0, false, false),
            NextRoundDecision::Continue { next_round: 1 }
        );
        assert_eq!(
            decide_next_goal_round(&p, 2, false, false),
            NextRoundDecision::StopBudgetExhausted
        );
        assert_eq!(
            decide_next_goal_round(&p, 1, true, false),
            NextRoundDecision::StopCompleted
        );
        assert_eq!(
            decide_next_goal_round(&p, 1, false, true),
            NextRoundDecision::StopAborted
        );
    }
}
