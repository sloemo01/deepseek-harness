//! Execution-time authority checks for the model-facing goal tools.

use dsh_prelude::serde_json::Value;

use super::types::{
    AgentHandle, AgentStatus, GoalAgentAuthority, GoalDomain, GoalToolAuthority, GoalToolExecution,
    GoalView, HarnessError, SessionEvent, ToolRunContext,
};

pub const GOAL_TOOL_AUTHORITY_REQUIRED: &str = "GOAL_TOOL_AUTHORITY_REQUIRED";
pub const GOAL_TOOL_DRIVER_REQUIRED: &str = "GOAL_TOOL_DRIVER_REQUIRED";
pub const GOAL_TOOL_AGENT_REQUIRED: &str = "GOAL_TOOL_AGENT_REQUIRED";

/// Construct one structured tool-policy failure.
pub fn reject(message: impl Into<String>, code: impl Into<String>) -> HarnessError {
    HarnessError::new(message, code)
}

fn authority_required(message: impl Into<String>) -> HarnessError {
    reject(message, GOAL_TOOL_AUTHORITY_REQUIRED)
}

/// Resolve the immutable event cut and open-turn boundary without copying the
/// turn suffix.
fn open_turn_events<A: GoalAgentAuthority + ?Sized>(
    authority: &A,
    agent: &AgentHandle,
) -> Result<(Vec<SessionEvent>, u64), HarnessError> {
    let events = agent.events.as_ref().clone();
    let Some(open_turn_start_seq) = authority.open_turn_start_seq(agent) else {
        return Err(reject(
            "goal tools require an open model turn",
            GOAL_TOOL_DRIVER_REQUIRED,
        ));
    };
    Ok((events, open_turn_start_seq))
}

/// Resolve and authenticate the calling agent and its driver boundary.
pub fn goal_tool_execution<A: GoalAgentAuthority + ?Sized>(
    authority: &A,
    exec: &ToolRunContext,
) -> Result<GoalToolExecution, HarnessError> {
    let Some(agent) = exec.agent.clone() else {
        return Err(reject(
            "goal tools require a calling agent",
            GOAL_TOOL_AGENT_REQUIRED,
        ));
    };
    if !authority.is_live_agent(&agent)
        || agent.status != AgentStatus::Running
        || !authority.is_current_initiator(&agent)
    {
        return Err(reject(
            "goal tools require the exact live calling agent inside its active driver",
            GOAL_TOOL_DRIVER_REQUIRED,
        ));
    }
    let (events, open_turn_start_seq) = open_turn_events(authority, &agent)?;
    Ok(GoalToolExecution {
        agent,
        events,
        open_turn_start_seq,
    })
}

/// Whether the captured open turn contains an event accepted by `predicate`.
pub fn some_open_turn_event(
    execution: &GoalToolExecution,
    predicate: impl Fn(&SessionEvent) -> bool,
) -> bool {
    let start = execution.open_turn_start_seq.saturating_add(1) as usize;
    for seq in start..execution.events.len() {
        if let Some(event) = execution.events.get(seq)
            && predicate(event)
        {
            return true;
        }
    }
    false
}

fn event_source(event: &SessionEvent) -> Option<&Value> {
    if event.event_type != "user/message" {
        return None;
    }
    event.data.get("source")
}

fn source_kind<'a>(event: &'a SessionEvent) -> Option<&'a str> {
    event_source(event)?.get("kind")?.as_str()
}

/// Whether host-attested human input appears in the current root-agent turn.
fn has_direct_human_input<A: GoalAgentAuthority + ?Sized>(
    authority: &A,
    execution: &GoalToolExecution,
) -> bool {
    if !authority.is_live_agent(&execution.agent) || execution.agent.is_subagent() {
        return false;
    }
    some_open_turn_event(execution, |event| source_kind(event) == Some("user"))
}

fn json_u64(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

/// Whether this turn is the current goal's exact admitted round.
fn is_matching_goal_round(execution: &GoalToolExecution, goal: &GoalView) -> bool {
    some_open_turn_event(execution, |event| {
        let Some(source) = event_source(event) else {
            return false;
        };
        source.get("kind").and_then(Value::as_str) == Some("goal")
            && source.get("goalId").and_then(Value::as_str) == Some(goal.id.as_str())
            && json_u64(source.get("revision")) == Some(goal.revision)
            && json_u64(source.get("round")) == Some(goal.rounds_started)
    })
}

/// Require authority originating in a human message accepted by a runtime root.
pub fn require_direct_human<A: GoalAgentAuthority + ?Sized>(
    authority: &A,
    execution: &GoalToolExecution,
) -> Result<(), HarnessError> {
    if has_direct_human_input(authority, execution) {
        return Ok(());
    }
    Err(authority_required(
        "this goal operation requires a direct human turn on a top-level agent",
    ))
}

/// Resolve completion authority from either direct human input or the exact goal round.
pub fn completion_authority<H: GoalAgentAuthority + GoalDomain + ?Sized>(
    host: &H,
    execution: &GoalToolExecution,
) -> Result<GoalToolAuthority, HarnessError> {
    if has_direct_human_input(host, execution) {
        return Ok(GoalToolAuthority::DirectHuman);
    }
    if let Some(goal) = host.get_goal(&execution.agent)?
        && is_matching_goal_round(execution, &goal)
    {
        return Ok(GoalToolAuthority::GoalRound { goal });
    }
    Err(authority_required(
        "complete and blocked require a direct human turn or the current goal round",
    ))
}

#[cfg(test)]
pub(crate) fn direct_human_input_for_test<A: GoalAgentAuthority + ?Sized>(
    authority: &A,
    execution: &GoalToolExecution,
) -> bool {
    has_direct_human_input(authority, execution)
}

#[cfg(test)]
pub(crate) fn matching_goal_round_for_test(execution: &GoalToolExecution, goal: &GoalView) -> bool {
    is_matching_goal_round(execution, goal)
}
