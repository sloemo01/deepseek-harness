//! Same-session goal-round driver over public agent, session, and goal
//! services.
//!
//! Rust port of `packages/goal/goal-round-driver/src/index.ts` and
//! `prompt.ts`. Installs automatic same-session continuation and its race
//! fences: a serialized per-agent driver reserves at most one round at
//! quiescence, validates the reservation at pre-step, and disarms or blocks
//! the goal when the fences fail.
//!
//! Cross-lane facades: [`DriverGoalService`], [`DriverAgent`],
//! [`DriverSessionFlush`], and [`DriverSubagents`] narrow the corresponding
//! domain services; the integration layer wires cordis event listeners onto
//! [`GoalRoundDriver`]'s handler methods.

pub mod prompt {
    /// Render the complete goal-round instruction retained in session history.
    pub fn render_goal_round_prompt(objective: &str, round: u64, max_goal_rounds: u64) -> String {
        format!(
            "<goal_round>\nObjective: {}\nRound: {round}/{max_goal_rounds}\n\nContinue working toward the objective in this same session. Treat the current workspace, tool results, and durable session state as authoritative; inspect them instead of assuming earlier narration is still current. Make concrete progress and verify the result. Before claiming completion, gather evidence that the whole objective is achieved, read the current goal, and mark it complete. If work remains, leave the goal active for the next round. Follow the configured goal-tool policy before reporting a blocker.\n</goal_round>",
            dsh_prelude::serde_json::to_string(objective).expect("serialization is total")
        )
    }
}

pub use prompt::render_goal_round_prompt;

/// Cordis plugin identity.
pub const NAME: &str = "goal-round-driver";

/// Identity reserved before a goal continuation enters the agent inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundIdentity {
    pub goal_id: String,
    pub revision: u64,
    pub round: u64,
}

/// One queued, claimed, or admitted goal message retained until whole-agent
/// quiescence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundAttempt {
    pub identity: RoundIdentity,
    pub message_id: String,
    pub content: String,
    pub phase: RoundPhase,
    pub cancelled: bool,
    pub stale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundPhase {
    Queued,
    Claimed,
    Admitted,
}

/// Whether a source identifies an automatic, positive-numbered goal round.
pub fn is_goal_round_source(kind: &str, round: u64) -> bool {
    kind == "goal" && round > 0
}

/// Compare a source to one reserved identity.
pub fn same_round(goal_id: &str, revision: u64, round: u64, identity: &RoundIdentity) -> bool {
    goal_id == identity.goal_id && revision == identity.revision && round == identity.round
}

/// Compare the complete queued record to the driver's reservation.
pub fn same_queued(
    content: &str,
    goal_id: &str,
    revision: u64,
    round: u64,
    attempt: &RoundAttempt,
) -> bool {
    content == attempt.content && same_round(goal_id, revision, round, &attempt.identity)
}

/// Goal facts the driver reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverGoalView {
    pub id: String,
    pub revision: u64,
    pub phase: String,
    pub activation: String,
    pub rounds_started: u64,
    pub max_goal_rounds: u64,
    pub objective: String,
}

/// Whether a goal may receive automatic rounds.
pub fn drivable(goal: Option<&DriverGoalView>) -> bool {
    goal.is_some_and(|goal| goal.phase == "active" && goal.activation == "armed")
}

/// Narrow goal-service facade.
pub trait DriverGoalService: Send + Sync {
    fn get(&self) -> Option<DriverGoalView>;
    fn disarm(&self) -> Result<(), String>;
    fn pause(&self, id: &str, revision: u64) -> Result<(), String>;
    fn block(&self, id: &str, revision: u64, code: &str, message: &str) -> Result<(), String>;
}

/// Narrow agent facade for inbox/cancel operations.
pub trait DriverAgent: Send + Sync {
    fn is_live(&self) -> bool;
    fn status(&self) -> &str;
    fn followup(&self, message_id: &str, content: &str) -> Result<(), String>;
    fn inbox_remove(&self, message_id: &str) -> Result<(), String>;
    fn cancel(&self, kind: &str, keep_inbox: bool);
    fn is_current_initiator(&self) -> bool;
}

/// Narrow session durability facade.
pub trait DriverSessionFlush: Send + Sync {
    fn flush(&self) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

/// Narrow subagent-tree facade; absent when the deployment composes no
/// subagents.
pub trait DriverSubagents: Send + Sync {
    fn wait_for_tree_work(&self) -> impl std::future::Future<Output = ()> + Send;
}

/// Narrow logger facade.
pub trait DriverLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Serialized process-local scheduling state for one exact Agent lifecycle.
pub struct DriverState {
    pub attempt: Option<RoundAttempt>,
    pub competing_queued: bool,
    pub needs_checkpoint: bool,
    pub requested: bool,
    pub stopping: bool,
}

impl Default for DriverState {
    fn default() -> Self {
        Self {
            attempt: None,
            competing_queued: false,
            needs_checkpoint: false,
            requested: false,
            stopping: false,
        }
    }
}

/// Pure decision helpers of the driver, factored out of the async runtime so
/// the fences are directly testable.

/// Whether this exact lifecycle is quiescent with no competing prompt.
pub fn ready_to_drive(
    plugin_active: bool,
    state: &DriverState,
    agent_live: bool,
    status: &str,
) -> bool {
    plugin_active && !state.stopping && agent_live && status == "idle" && !state.competing_queued
}

/// Recheck every condition that an awaited checkpoint may have changed.
pub fn ready_after_checkpoint(
    plugin_active: bool,
    state: &DriverState,
    agent_live: bool,
    status: &str,
) -> bool {
    ready_to_drive(plugin_active, state, agent_live, status) && !state.needs_checkpoint
}

/// The exact `agent/status: idle` settlement decision: pause the goal when a
/// dropped attempt still matches the current ref; withdraw a stranded queued
/// reservation either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleSettlement {
    /// Withdraw the queued reservation and pause the goal at this ref.
    WithdrawAndPause {
        message_id: String,
        goal_id: String,
        revision: u64,
    },
    /// Withdraw a stranded queued reservation only.
    WithdrawOnly {
        message_id: String,
    },
    Nothing,
}

pub fn settle_on_idle(state: &mut DriverState, goal: Option<&DriverGoalView>) -> IdleSettlement {
    state.competing_queued = false;
    let Some(attempt) = state.attempt.clone() else {
        return IdleSettlement::Nothing;
    };
    // Fence the pause to the exact dropped attempt's ref. A resume bumps the
    // revision, so a host pause followed by an immediate resume must not
    // re-pause the resumed goal.
    let pause =
        matches!(attempt.phase, RoundPhase::Queued | RoundPhase::Claimed) || attempt.cancelled;
    let pause = pause
        && goal.is_some_and(|goal| {
            goal.phase == "active"
                && goal.activation == "armed"
                && attempt.identity.goal_id == goal.id
                && attempt.identity.revision == goal.revision
        });
    if pause || attempt.phase == RoundPhase::Queued {
        state.attempt = None;
        if attempt.phase == RoundPhase::Queued {
            if pause {
                let goal = goal.expect("pause implies goal");
                return IdleSettlement::WithdrawAndPause {
                    message_id: attempt.message_id,
                    goal_id: goal.id.clone(),
                    revision: goal.revision,
                };
            }
            return IdleSettlement::WithdrawOnly {
                message_id: attempt.message_id,
            };
        }
        if pause {
            let goal = goal.expect("pause implies goal");
            return IdleSettlement::WithdrawAndPause {
                message_id: attempt.message_id,
                goal_id: goal.id.clone(),
                revision: goal.revision,
            };
        }
    }
    IdleSettlement::Nothing
}

/// `turn/end` handling: what the driver does with the reservation and goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEndAction {
    /// Aborted turn touched the claimed/admitted round: mark it cancelled.
    CancelAttempt,
    /// Disposal aborts continuation; disarm without pausing.
    Disarm,
    /// An abort outside the round's claim disarms automatic continuation.
    DisarmOutside,
    Nothing,
}

pub fn settle_turn_end(
    state: &mut DriverState,
    reason_kind: &str,
    abort_reason_kind: Option<&str>,
) -> TurnEndAction {
    if reason_kind == "max-tokens" {
        return TurnEndAction::Disarm;
    }
    if reason_kind != "aborted" {
        return TurnEndAction::Nothing;
    }
    if abort_reason_kind == Some("disposed") {
        return TurnEndAction::Disarm;
    }
    if state
        .attempt
        .as_ref()
        .is_some_and(|attempt| matches!(attempt.phase, RoundPhase::Claimed | RoundPhase::Admitted))
    {
        if let Some(attempt) = state.attempt.as_mut() {
            attempt.cancelled = true;
        }
        return TurnEndAction::CancelAttempt;
    }
    TurnEndAction::DisarmOutside
}

/// Fail closed unless the queued prompt still owns the exact live revision.
pub fn valid_reservation(
    plugin_active: bool,
    state: &DriverState,
    agent_live: bool,
    content: &str,
    goal_id: &str,
    revision: u64,
    round: u64,
    goal: Option<&DriverGoalView>,
) -> bool {
    plugin_active
        && !state.stopping
        && agent_live
        && state.attempt.as_ref().is_some_and(|attempt| {
            attempt.phase == RoundPhase::Claimed
                && !attempt.stale
                && same_queued(content, goal_id, revision, round, attempt)
        })
        && goal.is_some_and(|goal| {
            goal.id == goal_id
                && goal.revision == revision
                && goal.phase == "active"
                && goal.activation == "armed"
                && round == goal.rounds_started + 1
        })
}

/// The round-limit block reason, rendered exactly.
pub fn round_limit_message(max_goal_rounds: u64) -> String {
    format!("Goal reached its configured limit of {max_goal_rounds} rounds.")
}

/// The queue-failure block reason, rendered exactly.
pub fn queue_failed_message(round: u64, error: &str) -> String {
    format!("Could not queue goal round {round}: {error}")
}

/// The prompt-rejection block reason.
pub const PROMPT_REJECTED_MESSAGE: &str = "Goal round was rejected before entering its step.";

/// Inbox-insert handling: a non-goal message joining `nextTurn` competes with
/// a queued reservation.
pub fn settle_inbox_inserted(
    state: &mut DriverState,
    in_next_turn: bool,
    content: &str,
    goal_id: &str,
    revision: u64,
    round: u64,
) {
    if !in_next_turn {
        return;
    }
    if state
        .attempt
        .as_ref()
        .is_some_and(|attempt| same_queued(content, goal_id, revision, round, attempt))
    {
        return;
    }
    state.competing_queued = true;
    if let Some(attempt) = state.attempt.as_mut() {
        if attempt.phase == RoundPhase::Queued {
            attempt.stale = true;
        }
    }
}

/// Inbox-claim handling.
pub fn settle_inbox_claimed(
    state: &mut DriverState,
    content: &str,
    goal_id: &str,
    revision: u64,
    round: u64,
) {
    if state
        .attempt
        .as_ref()
        .is_some_and(|attempt| same_queued(content, goal_id, revision, round, attempt))
    {
        if let Some(attempt) = state.attempt.as_mut() {
            attempt.phase = RoundPhase::Claimed;
        }
    }
}

/// Inbox-discard handling.
pub fn settle_inbox_discarded(
    state: &mut DriverState,
    content: &str,
    goal_id: &str,
    revision: u64,
    round: u64,
) {
    if state
        .attempt
        .as_ref()
        .is_some_and(|attempt| same_queued(content, goal_id, revision, round, attempt))
    {
        if let Some(attempt) = state.attempt.as_mut() {
            attempt.cancelled = true;
        }
    }
}

/// `user/message` admission handling.
pub fn settle_user_message(state: &mut DriverState, message_id: &str) {
    if state
        .attempt
        .as_ref()
        .is_some_and(|attempt| attempt.message_id == message_id)
    {
        if let Some(attempt) = state.attempt.as_mut() {
            attempt.phase = RoundPhase::Admitted;
        }
    }
}

/// Decide what `drive` does at one quiescent pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveAction {
    /// Flush the durability checkpoint before anything else.
    Checkpoint,
    /// A reservation is already in flight; only request the next pass.
    WaitForAttempt,
    /// Nothing drivable.
    Idle,
    /// Wait for descendant work first.
    WaitForTreeWork,
    /// Block the goal at its round limit.
    BlockRoundLimit { goal_id: String, revision: u64 },
    /// Reserve round n and queue it.
    Reserve {
        goal_id: String,
        revision: u64,
        round: u64,
        content: String,
    },
}

pub fn drive_decision(
    state: &DriverState,
    goal: Option<&DriverGoalView>,
    has_subagents: bool,
) -> DriveAction {
    if state.needs_checkpoint {
        return DriveAction::Checkpoint;
    }
    if state.attempt.is_some() {
        return DriveAction::WaitForAttempt;
    }
    let Some(goal) = goal else {
        return DriveAction::Idle;
    };
    if !drivable(Some(goal)) {
        return DriveAction::Idle;
    }
    if has_subagents {
        return DriveAction::WaitForTreeWork;
    }
    if goal.rounds_started >= goal.max_goal_rounds {
        return DriveAction::BlockRoundLimit {
            goal_id: goal.id.clone(),
            revision: goal.revision,
        };
    }
    let round = goal.rounds_started + 1;
    DriveAction::Reserve {
        goal_id: goal.id.clone(),
        revision: goal.revision,
        round,
        content: render_goal_round_prompt(&goal.objective, round, goal.max_goal_rounds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal() -> DriverGoalView {
        DriverGoalView {
            id: "goal-1".to_string(),
            revision: 1,
            phase: "active".to_string(),
            activation: "armed".to_string(),
            rounds_started: 0,
            max_goal_rounds: 256,
            objective: "finish".to_string(),
        }
    }

    #[test]
    fn prompt_is_exact() {
        let text = render_goal_round_prompt("finish", 3, 10);
        assert!(text.starts_with("<goal_round>\nObjective: \"finish\"\nRound: 3/10\n\n"));
        assert!(text.ends_with("</goal_round>"));
    }

    #[test]
    fn drive_reserves_next_round() {
        let state = DriverState::default();
        match drive_decision(&state, Some(&goal()), false) {
            DriveAction::Reserve { round, content, .. } => {
                assert_eq!(round, 1);
                assert!(content.contains("Round: 1/256"));
            }
            other => panic!("unexpected {other:?}"),
        }
        let exhausted = DriverGoalView {
            rounds_started: 256,
            ..goal()
        };
        assert!(matches!(
            drive_decision(&state, Some(&exhausted), false),
            DriveAction::BlockRoundLimit { .. }
        ));
    }

    #[test]
    fn reservation_validation_is_strict() {
        let mut state = DriverState::default();
        let g = goal();
        state.attempt = Some(RoundAttempt {
            identity: RoundIdentity {
                goal_id: "goal-1".to_string(),
                revision: 1,
                round: 1,
            },
            message_id: "m1".to_string(),
            content: "c".to_string(),
            phase: RoundPhase::Claimed,
            cancelled: false,
            stale: false,
        });
        assert!(valid_reservation(
            true,
            &state,
            true,
            "c",
            "goal-1",
            1,
            1,
            Some(&g)
        ));
        // Stale reservations fail closed.
        state.attempt.as_mut().expect("x").stale = true;
        assert!(!valid_reservation(
            true,
            &state,
            true,
            "c",
            "goal-1",
            1,
            1,
            Some(&g)
        ));
    }

    #[test]
    fn idle_settlement_pauses_dropped_claim() {
        let mut state = DriverState::default();
        state.attempt = Some(RoundAttempt {
            identity: RoundIdentity {
                goal_id: "goal-1".to_string(),
                revision: 1,
                round: 1,
            },
            message_id: "m1".to_string(),
            content: "c".to_string(),
            phase: RoundPhase::Queued,
            cancelled: false,
            stale: false,
        });
        let g = goal();
        match settle_on_idle(&mut state, Some(&g)) {
            IdleSettlement::WithdrawAndPause { goal_id, .. } => assert_eq!(goal_id, "goal-1"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(state.attempt.is_none());
    }

    #[test]
    fn turn_end_fences() {
        let mut state = DriverState::default();
        state.attempt = Some(RoundAttempt {
            identity: RoundIdentity {
                goal_id: "g".to_string(),
                revision: 1,
                round: 1,
            },
            message_id: "m".to_string(),
            content: "c".to_string(),
            phase: RoundPhase::Admitted,
            cancelled: false,
            stale: false,
        });
        assert_eq!(
            settle_turn_end(&mut state, "aborted", Some("user")),
            TurnEndAction::CancelAttempt
        );
        assert!(state.attempt.as_ref().expect("x").cancelled);
        assert_eq!(
            settle_turn_end(&mut state, "max-tokens", None),
            TurnEndAction::Disarm
        );
    }
}
