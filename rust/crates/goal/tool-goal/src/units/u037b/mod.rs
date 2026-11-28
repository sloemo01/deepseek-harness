//! Model-facing `get_goal`, `create_goal`, and `update_goal` tools over the
//! persisted same-session goal domain.
//!
//! Rust port of `packages/goal/tool-goal/src/index.ts`, `authority.ts`, and
//! `wrapup.ts`.
//!
//! Cross-lane facades: [`ToolGoalService`] narrows the goal domain service;
//! [`ToolGoalAuthority`]/[`ToolGoalExecution`] capture the execution-time
//! authority checks the integration layer authenticates against the live
//! agent registry and session turn boundary.

use dsh_prelude::serde_json::{self, json};

/// Cordis plugin identity.
pub const NAME: &str = "tool-goal";

pub const CREATE_DESCRIPTION: &str = "Create a persisted goal that keeps this session working across automatic continuation rounds. Use it when the direct human request is a long-running objective, even if the user did not say \"goal\"; not for single-turn work.";

pub const GET_DESCRIPTION: &str =
    "Read the current session goal, including the id and revision that update_goal requires.";

/// Structured tool-policy failure.
#[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct GoalToolError {
    pub message: String,
    pub code: String,
}

impl GoalToolError {
    pub fn new(message: impl Into<String>, code: &str) -> Self {
        Self {
            message: message.into(),
            code: code.to_string(),
        }
    }
}

/// Validate config even when apply is called directly outside Loader
/// normalization.
pub fn resolve_config(blocked_after_consecutive_rounds: Option<u64>) -> Result<u64, GoalToolError> {
    let blocked_after = blocked_after_consecutive_rounds.unwrap_or(3);
    if blocked_after < 1 {
        return Err(GoalToolError::new(
            "blockedAfterConsecutiveRounds must be a positive safe integer",
            "GOAL_TOOL_CONFIG_INVALID",
        ));
    }
    Ok(blocked_after)
}

/// Render policy guidance with its deployment-selected blocked threshold.
pub fn guidance(blocked_after: u64) -> String {
    format!(
        "create_goal may infer goal intent from a direct human request in any language. After session resume or fork, an active goal is disarmed: when a human asks to continue or resume in any wording or language, use update_goal action resume to rearm it. Mark complete only when the objective is actually achieved. Mark blocked only after the same blocking condition persists for at least {blocked_after} consecutive goal rounds, and report that concrete condition in blocked_reason; difficulty, uncertainty, or useful remaining work is not blocked."
    )
}

/// Whether optional text is meaningful rather than a strict-schema empty
/// filler.
pub fn has_text(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

/// Whether an optional round cap is meaningful rather than a strict-schema
/// zero filler.
pub fn has_round_cap(value: Option<u64>) -> bool {
    value.is_some_and(|value| value != 0)
}

/// Build the exact compare-and-set ref from model arguments.
pub fn goal_ref(goal_id: &str, revision: u64) -> Result<(String, u64), GoalToolError> {
    if goal_id.is_empty() || goal_id != goal_id.trim() || revision < 1 {
        return Err(GoalToolError::new(
            "goal_id must be non-empty and revision must be a positive safe integer",
            "GOAL_TOOL_INVALID_UPDATE",
        ));
    }
    Ok((goal_id.to_string(), revision))
}

/// Goal facts mirrored from the domain service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolGoalView {
    pub id: String,
    pub revision: u64,
    pub objective: String,
    pub phase: String,
    pub rounds_started: u64,
    pub max_goal_rounds: u64,
    pub activation: String,
    pub blocked_reason: Option<(String, String)>,
}

/// Stable compact model result; activation is an observation, not replay
/// state.
pub fn goal_value(goal: Option<&ToolGoalView>) -> serde_json::Value {
    let Some(goal) = goal else {
        return json!({ "goal": null });
    };
    let mut snapshot = json!({
        "id": goal.id,
        "revision": goal.revision,
        "objective": goal.objective,
        "phase": goal.phase,
        "roundsStarted": goal.rounds_started,
        "maxGoalRounds": goal.max_goal_rounds,
    });
    if let Some((code, message)) = &goal.blocked_reason {
        snapshot["blockedReason"] = json!({ "code": code, "message": message });
    }
    json!({ "goal": snapshot, "activation": goal.activation })
}

pub mod wrapup {
    const GROUNDING: &str = "Report only what earlier rounds and tool results in this session actually establish; when a detail is not in the session, say so instead of inventing it. ";

    /// Render the closing-message instruction injected after an autonomous
    /// goal round reports `complete` or `blocked`, replacing the former hard
    /// turn stop so the model still addresses the user once before the turn
    /// ends.
    pub fn render_wrapup_context(objective: &str, blocked_reason: Option<&str>) -> String {
        let heading = format!(
            "Objective: {}\n",
            dsh_prelude::serde_json::to_string(objective).expect("serialization is total")
        );
        match blocked_reason {
            None => format!(
                "<goal_complete>\n{heading}The goal is marked complete and this autonomous run is ending. Write the closing message to the user now: state the outcome, summarize what was done and how it was verified, and point to the concrete results (files, commits, or other artifacts). {GROUNDING}Note anything the user should review or do next. Address the user directly. Do not call any more tools in this run; further work waits for the user's next instruction.\n</goal_complete>"
            ),
            Some(reason) => format!(
                "<goal_blocked>\n{heading}Blocked: {}\nThe goal is marked blocked and this autonomous run is ending. Write the closing message to the user now: state what has been completed so far, describe the concrete blocking condition and what you tried, and say exactly what you need from the user to continue. {GROUNDING}Address the user directly. Do not call any more tools in this run; further work waits for the user's next instruction.\n</goal_blocked>",
                dsh_prelude::serde_json::to_string(reason).expect("serialization is total")
            ),
        }
    }
}

pub use wrapup::render_wrapup_context;

pub mod authority {
    use super::{GoalToolError, ToolGoalView};

    /// Hard authority granted to one state-changing call.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum GoalToolAuthority {
        DirectHuman,
        GoalRound { goal: ToolGoalView },
    }

    fn reject(message: &str, code: &str) -> GoalToolError {
        GoalToolError::new(message, code)
    }

    /// Reduced open-turn fact supplied by the integration layer: one event
    /// of the open turn with its kind and goal-attribution fields.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct OpenTurnUserMessage {
        pub source_kind: String,
        pub goal_id: Option<String>,
        pub revision: Option<u64>,
        pub round: Option<u64>,
    }

    /// Whether host-attested human input appears in the current root-agent
    /// turn. `origin` is the session-header origin; subagents never carry
    /// direct-human authority.
    pub fn has_direct_human_input(
        agent_live: bool,
        origin: &str,
        open_turn: &[OpenTurnUserMessage],
    ) -> bool {
        if !agent_live || origin == "subagent" {
            return false;
        }
        open_turn.iter().any(|event| event.source_kind == "user")
    }

    /// Whether this turn is the current goal's exact admitted round.
    pub fn is_matching_goal_round(open_turn: &[OpenTurnUserMessage], goal: &ToolGoalView) -> bool {
        open_turn.iter().any(|event| {
            event.source_kind == "goal"
                && event.goal_id.as_deref() == Some(&goal.id)
                && event.revision == Some(goal.revision)
                && event.round == Some(goal.rounds_started)
        })
    }

    /// Require authority originating in a human message accepted by a
    /// runtime root.
    pub fn require_direct_human(
        agent_live: bool,
        origin: &str,
        open_turn: &[OpenTurnUserMessage],
    ) -> Result<(), GoalToolError> {
        if has_direct_human_input(agent_live, origin, open_turn) {
            return Ok(());
        }
        Err(reject(
            "this goal operation requires a direct human turn on a top-level agent",
            "GOAL_TOOL_AUTHORITY_REQUIRED",
        ))
    }

    /// Resolve completion authority from either direct human input or the
    /// exact goal round.
    pub fn completion_authority(
        agent_live: bool,
        origin: &str,
        open_turn: &[OpenTurnUserMessage],
        goal: Option<&ToolGoalView>,
    ) -> Result<GoalToolAuthority, GoalToolError> {
        if has_direct_human_input(agent_live, origin, open_turn) {
            return Ok(GoalToolAuthority::DirectHuman);
        }
        if let Some(goal) = goal {
            if is_matching_goal_round(open_turn, goal) {
                return Ok(GoalToolAuthority::GoalRound { goal: goal.clone() });
            }
        }
        Err(reject(
            "complete and blocked require a direct human turn or the current goal round",
            "GOAL_TOOL_AUTHORITY_REQUIRED",
        ))
    }
}

pub use authority::{
    GoalToolAuthority, OpenTurnUserMessage, completion_authority, require_direct_human,
};

/// `update_goal` pause/resume fence: the model cannot resume a paused goal.
pub fn check_resume_fence(
    action: &str,
    ref_id: &str,
    ref_revision: u64,
    current: Option<&ToolGoalView>,
) -> Result<(), GoalToolError> {
    if action == "resume"
        && current.is_some_and(|current| {
            current.id == ref_id && current.revision == ref_revision && current.phase == "paused"
        })
    {
        return Err(GoalToolError::new(
            "the model cannot resume a paused goal; the user must resume it",
            "GOAL_TOOL_RESUME_PAUSED",
        ));
    }
    Ok(())
}

/// `update_goal` blocked-reason requirement.
pub fn check_blocked_reason(
    action: &str,
    blocked_reason: Option<&str>,
) -> Result<(), GoalToolError> {
    if action == "blocked" && blocked_reason.is_none_or(|reason| reason.trim().is_empty()) {
        return Err(GoalToolError::new(
            "blocked_reason is required with action blocked",
            "GOAL_TOOL_INVALID_UPDATE",
        ));
    }
    Ok(())
}

/// `update_goal` blocked threshold during an automatic continuation.
pub fn check_block_threshold(
    action: &str,
    authority: &GoalToolAuthority,
    blocked_after: u64,
) -> Result<(), GoalToolError> {
    if action == "blocked" {
        if let GoalToolAuthority::GoalRound { goal } = authority {
            if goal.rounds_started < blocked_after {
                return Err(GoalToolError::new(
                    format!(
                        "blocked requires at least {blocked_after} consecutive goal rounds; current round is {}",
                        goal.rounds_started
                    ),
                    "GOAL_TOOL_BLOCK_THRESHOLD",
                ));
            }
        }
    }
    Ok(())
}

/// Narrow goal-service facade used by the tool executors.
pub trait ToolGoalService: Send + Sync {
    fn get(&self) -> Option<ToolGoalView>;
    fn create(&self, objective: &str, max_goal_rounds: Option<u64>)
    -> Result<ToolGoalView, String>;
    fn edit(
        &self,
        id: &str,
        revision: u64,
        objective: Option<&str>,
        max_goal_rounds: Option<u64>,
    ) -> Result<ToolGoalView, String>;
    fn pause(&self, id: &str, revision: u64) -> Result<ToolGoalView, String>;
    fn resume(&self, id: &str, revision: u64) -> Result<ToolGoalView, String>;
    fn complete(&self, id: &str, revision: u64) -> Result<ToolGoalView, String>;
    fn block(
        &self,
        id: &str,
        revision: u64,
        code: &str,
        message: &str,
    ) -> Result<ToolGoalView, String>;
}

/// The update_goal tool execution over validated inputs; returns the compact
/// goal value plus the wrap-up context when an autonomous goal round reports
/// a terminal state.
pub fn execute_update_goal(
    goals: &dyn ToolGoalService,
    action: &str,
    goal_id: &str,
    revision: u64,
    objective: Option<&str>,
    max_goal_rounds: Option<u64>,
    blocked_reason: Option<&str>,
    agent_live: bool,
    origin: &str,
    open_turn: &[OpenTurnUserMessage],
    blocked_after: u64,
) -> Result<(serde_json::Value, Option<String>), GoalToolError> {
    let (ref_id, ref_revision) = goal_ref(goal_id, revision)?;
    match action {
        "edit" => {
            require_direct_human(agent_live, origin, open_turn)?;
            let objective = if has_text(objective) { objective } else { None };
            let cap = if has_round_cap(max_goal_rounds) {
                max_goal_rounds
            } else {
                None
            };
            let goal = goals
                .edit(&ref_id, ref_revision, objective, cap)
                .map_err(|message| GoalToolError::new(message, "GOAL_TOOL_DOMAIN"))?;
            return Ok((goal_value(Some(&goal)), None));
        }
        "pause" | "resume" => {
            require_direct_human(agent_live, origin, open_turn)?;
            let current = goals.get();
            check_resume_fence(action, &ref_id, ref_revision, current.as_ref())?;
            let goal = if action == "pause" {
                goals.pause(&ref_id, ref_revision)
            } else {
                goals.resume(&ref_id, ref_revision)
            }
            .map_err(|message| GoalToolError::new(message, "GOAL_TOOL_DOMAIN"))?;
            return Ok((goal_value(Some(&goal)), None));
        }
        "complete" | "blocked" => {}
        other => {
            return Err(GoalToolError::new(
                format!("unknown update_goal action {other}"),
                "GOAL_TOOL_INVALID_UPDATE",
            ));
        }
    }
    let authority = completion_authority(agent_live, origin, open_turn, goals.get().as_ref())?;
    check_blocked_reason(action, blocked_reason)?;
    check_block_threshold(action, &authority, blocked_after)?;
    let goal = if action == "complete" {
        goals.complete(&ref_id, ref_revision)
    } else {
        goals.block(
            &ref_id,
            ref_revision,
            "model-reported",
            blocked_reason.unwrap_or(""),
        )
    }
    .map_err(|message| GoalToolError::new(message, "GOAL_TOOL_DOMAIN"))?;
    let wrapup = if matches!(authority, GoalToolAuthority::GoalRound { .. }) {
        Some(render_wrapup_context(
            &goal.objective,
            if action == "complete" {
                None
            } else {
                blocked_reason
            },
        ))
    } else {
        None
    };
    Ok((goal_value(Some(&goal)), wrapup))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> ToolGoalView {
        ToolGoalView {
            id: "goal-1".to_string(),
            revision: 2,
            objective: "finish".to_string(),
            phase: "active".to_string(),
            rounds_started: 1,
            max_goal_rounds: 256,
            activation: "armed".to_string(),
            blocked_reason: None,
        }
    }

    #[test]
    fn value_shape_is_exact() {
        let value = goal_value(Some(&view()));
        assert_eq!(value["goal"]["id"], "goal-1");
        assert_eq!(value["goal"]["roundsStarted"], 1);
        assert_eq!(value["activation"], "armed");
        assert!(value["goal"].get("blockedReason").is_none());
        assert_eq!(goal_value(None), json!({ "goal": null }));
    }

    #[test]
    fn authority_requires_human_or_round() {
        let goal = view();
        let human = OpenTurnUserMessage {
            source_kind: "user".to_string(),
            goal_id: None,
            revision: None,
            round: None,
        };
        assert!(completion_authority(true, "root", &[human.clone()], None).is_ok());
        assert!(completion_authority(true, "subagent", &[human], None).is_err());
        let round = OpenTurnUserMessage {
            source_kind: "goal".to_string(),
            goal_id: Some("goal-1".to_string()),
            revision: Some(2),
            round: Some(1),
        };
        let authority =
            completion_authority(true, "root", &[round], Some(&goal)).expect("round authority");
        assert!(matches!(authority, GoalToolAuthority::GoalRound { .. }));
    }

    #[test]
    fn wrapup_is_exact() {
        let text = render_wrapup_context("finish", None);
        assert!(text.starts_with("<goal_complete>\nObjective: \"finish\"\n"));
        assert!(text.ends_with("</goal_complete>"));
        let blocked = render_wrapup_context("finish", Some("no network"));
        assert!(blocked.contains("Blocked: \"no network\""));
        assert!(blocked.starts_with("<goal_blocked>"));
    }

    #[test]
    fn fences_reject_invalid_updates() {
        assert!(goal_ref("  ", 1).is_err());
        assert!(goal_ref("goal-1", 0).is_err());
        assert!(check_blocked_reason("blocked", None).is_err());
        assert!(check_blocked_reason("blocked", Some("   ")).is_err());
        assert!(check_blocked_reason("blocked", Some("no network")).is_ok());
        let paused = ToolGoalView {
            phase: "paused".to_string(),
            ..view()
        };
        assert!(check_resume_fence("resume", "goal-1", 2, Some(&paused)).is_err());
        assert!(check_resume_fence("resume", "goal-1", 3, Some(&paused)).is_ok());
    }
}
