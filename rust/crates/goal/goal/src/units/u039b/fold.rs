//! Pure replay fold and strict decoder for durable goal changes.
//!
//! Rust port of `packages/goal/goal/src/fold.ts`. The decoder reads the same
//! JSON payload shape the TypeScript zod-less strict decoder validates,
//! including exact key sets, since replay validation is durable-format
//! enforcement.

use super::types::{
    FoldedGoal, GOAL_CHANGE_VERSION, GoalBlockReason, GoalChangeMeta, GoalClearChangeMeta, GoalId,
    GoalMessageSource, GoalOperation, GoalPhase, GoalRef, GoalSnapshot, GoalSnapshotChangeMeta,
};
use dsh_prelude::serde_json::Value;
use std::collections::HashSet;

/// Mutable accumulator kept private to the pure fold.
#[derive(Debug, Clone, Default)]
pub struct GoalFoldState {
    pub goal: Option<GoalSnapshot>,
    pub rounds_started: u64,
    pub created_at: Option<f64>,
    pub updated_at: Option<f64>,
    pub last_ref: Option<GoalRef>,
    pub seen_goal_ids: HashSet<GoalId>,
}

/// Build an empty replay accumulator.
pub fn empty_goal_fold_state() -> GoalFoldState {
    GoalFoldState::default()
}

fn sorted_keys(value: &serde_json::Map<String, Value>) -> String {
    let mut keys: Vec<&str> = value.keys().map(String::as_str).collect();
    keys.sort();
    keys.join(",")
}

fn positive_integer(value: Option<&Value>, field: &str) -> Result<u64, String> {
    match value.and_then(Value::as_u64) {
        Some(number) if number >= 1 => Ok(number),
        _ => Err(format!(
            "goal change {field} must be a positive safe integer"
        )),
    }
}

fn non_negative_integer(value: Option<&Value>, field: &str) -> Result<u64, String> {
    match value.and_then(Value::as_u64) {
        Some(number) => Ok(number),
        _ => Err(format!(
            "goal change {field} must be a non-negative safe integer"
        )),
    }
}

fn lower_kebab(value: &str) -> bool {
    let mut segments = value.split('-').peekable();
    match segments.next() {
        Some(first)
            if !first.is_empty()
                && first
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && first.chars().next().is_some_and(|c| c.is_ascii_lowercase()) => {}
        _ => return false,
    }
    segments.all(|segment| {
        !segment.is_empty()
            && segment
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

/// Decode one canonical blocker explanation.
fn decode_block_reason(value: &Value) -> Result<GoalBlockReason, String> {
    let Some(record) = value.as_object() else {
        return Err(
            "goal change goal.blockedReason must have exactly code and message fields".to_string(),
        );
    };
    if sorted_keys(record) != "code,message" {
        return Err(
            "goal change goal.blockedReason must have exactly code and message fields".to_string(),
        );
    }
    let code = record.get("code").and_then(Value::as_str).unwrap_or("");
    if !lower_kebab(code) {
        return Err("goal change goal.blockedReason.code must be lower-kebab-case".to_string());
    }
    let message = record.get("message").and_then(Value::as_str).unwrap_or("");
    if message.trim().is_empty() || message != message.trim() {
        return Err(
            "goal change goal.blockedReason.message must be non-empty and normalized".to_string(),
        );
    }
    Ok(GoalBlockReason {
        code: code.to_string(),
        message: message.to_string(),
    })
}

/// Decode and validate one snapshot.
fn decode_snapshot(value: &Value) -> Result<GoalSnapshot, String> {
    let Some(record) = value.as_object() else {
        return Err("goal change goal must be a record".to_string());
    };
    let id = record.get("id").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return Err("goal change goal.id must be a non-empty string".to_string());
    }
    let objective = record
        .get("objective")
        .and_then(Value::as_str)
        .unwrap_or("");
    if objective.trim().is_empty() || objective != objective.trim() {
        return Err("goal change goal.objective must be non-empty and normalized".to_string());
    }
    let phase_text = record.get("phase").and_then(Value::as_str).unwrap_or("");
    let phase = match phase_text {
        "active" => GoalPhase::Active,
        "paused" => GoalPhase::Paused,
        "blocked" => GoalPhase::Blocked,
        "complete" => GoalPhase::Complete,
        _ => return Err("goal change goal.phase is invalid".to_string()),
    };
    let expected_keys = if phase == GoalPhase::Blocked {
        "blockedReason,id,maxGoalRounds,objective,phase,revision"
    } else {
        "id,maxGoalRounds,objective,phase,revision"
    };
    if sorted_keys(record) != expected_keys {
        return Err(format!(
            "goal change goal for phase {} must have exactly {expected_keys} fields",
            phase.as_str()
        ));
    }
    Ok(GoalSnapshot {
        id: id.to_string(),
        revision: positive_integer(record.get("revision"), "goal.revision")?,
        objective: objective.to_string(),
        phase,
        max_goal_rounds: positive_integer(record.get("maxGoalRounds"), "goal.maxGoalRounds")?,
        blocked_reason: if phase == GoalPhase::Blocked {
            Some(decode_block_reason(
                record.get("blockedReason").unwrap_or(&Value::Null),
            )?)
        } else {
            None
        },
    })
}

/// Decode and validate one ref.
fn decode_ref(value: &Value) -> Result<GoalRef, String> {
    let Some(record) = value.as_object() else {
        return Err("goal clear tombstone must have exactly id and revision fields".to_string());
    };
    if sorted_keys(record) != "id,revision" {
        return Err("goal clear tombstone must have exactly id and revision fields".to_string());
    }
    let id = record.get("id").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return Err("goal clear tombstone id must be a non-empty string".to_string());
    }
    Ok(GoalRef {
        id: id.to_string(),
        revision: positive_integer(record.get("revision"), "cleared.revision")?,
    })
}

/// Decode a value that declares itself as a goal change. Unrelated values
/// return `None`; malformed goal changes fail replay loudly.
pub fn decode_goal_change(value: &Value) -> Result<Option<GoalChangeMeta>, String> {
    let Some(record) = value.as_object() else {
        return Ok(None);
    };
    if record.get("kind").and_then(Value::as_str) != Some("goal/change") {
        return Ok(None);
    }
    if record.get("version").and_then(Value::as_u64) != Some(GOAL_CHANGE_VERSION) {
        return Err(format!(
            "unsupported goal change version {}",
            record.get("version").unwrap_or(&Value::Null)
        ));
    }
    let operation = record
        .get("operation")
        .and_then(Value::as_str)
        .unwrap_or("");
    if operation == "clear" {
        let allowed = "cleared,clearedAt,kind,operation,version";
        if sorted_keys(record) != allowed {
            return Err(format!(
                "goal clear change must have exactly {allowed} fields"
            ));
        }
        return Ok(Some(GoalChangeMeta::Clear(GoalClearChangeMeta {
            cleared: decode_ref(record.get("cleared").unwrap_or(&Value::Null))?,
            cleared_at: non_negative_integer(record.get("clearedAt"), "clearedAt")? as f64,
        })));
    }
    let parsed = GoalOperation::parse(operation);
    if parsed.is_none() || parsed == Some(GoalOperation::Clear) {
        return Err("goal change operation is invalid".to_string());
    }
    let allowed = "createdAt,goal,kind,operation,roundsStarted,updatedAt,version";
    if sorted_keys(record) != allowed {
        return Err(format!(
            "goal snapshot change must have exactly {allowed} fields"
        ));
    }
    let created_at = non_negative_integer(record.get("createdAt"), "createdAt")?;
    let updated_at = non_negative_integer(record.get("updatedAt"), "updatedAt")?;
    if updated_at < created_at {
        return Err("goal change updatedAt cannot precede createdAt".to_string());
    }
    Ok(Some(GoalChangeMeta::Snapshot(GoalSnapshotChangeMeta {
        operation: parsed.expect("checked above"),
        goal: decode_snapshot(record.get("goal").unwrap_or(&Value::Null))?,
        rounds_started: non_negative_integer(record.get("roundsStarted"), "roundsStarted")?,
        created_at: created_at as f64,
        updated_at: updated_at as f64,
    })))
}

/// Narrow model attribution to a valid goal source, or `None` for another
/// source kind. Mirrors `goalSource`: malformed goal attribution is a replay
/// failure.
pub fn goal_source(
    kind: &str,
    goal_id: Option<&str>,
    revision: Option<u64>,
    round: Option<u64>,
) -> Result<Option<GoalMessageSource>, String> {
    if kind != "goal" {
        return Ok(None);
    }
    let valid = goal_id.is_some_and(|id| !id.is_empty())
        && revision.is_some_and(|revision| revision >= 1)
        && round.is_some_and(|round| round >= 1);
    if !valid {
        return Err("goal message source is invalid".to_string());
    }
    Ok(Some(GoalMessageSource {
        goal_id: goal_id.expect("validated").to_string(),
        revision: revision.expect("validated"),
        round: round.expect("validated"),
    }))
}

/// Require two snapshots to retain fields that only `edit` may replace.
fn require_same_definition(
    current: &GoalSnapshot,
    next: &GoalSnapshot,
    operation: GoalOperation,
) -> Result<(), String> {
    if next.objective != current.objective || next.max_goal_rounds != current.max_goal_rounds {
        return Err(format!(
            "goal {} cannot change objective or maxGoalRounds",
            operation.as_str()
        ));
    }
    Ok(())
}

/// Require one exact next revision of the current goal.
fn require_next_revision(
    current: &GoalSnapshot,
    next: &GoalRef,
    operation: GoalOperation,
) -> Result<(), String> {
    if next.id != current.id || next.revision != current.revision + 1 {
        return Err(format!(
            "goal {} must advance the current goal by one revision",
            operation.as_str()
        ));
    }
    Ok(())
}

/// Validate one non-create snapshot operation against the preceding
/// projection.
fn validate_snapshot_transition(
    state: &GoalFoldState,
    change: &GoalSnapshotChangeMeta,
    current: &GoalSnapshot,
) -> Result<(), String> {
    let next = &change.goal;
    require_next_revision(current, &next.goal_ref(), change.operation)?;
    let Some(state_updated_at) = state.updated_at else {
        return Err("current goal fold lacks updatedAt".to_string());
    };
    if change.created_at != state.created_at.unwrap_or(f64::NAN)
        || change.updated_at < state_updated_at
        || change.rounds_started != state.rounds_started
    {
        return Err(format!(
            "goal {} does not preserve the current counters and timestamps",
            change.operation.as_str()
        ));
    }
    match change.operation {
        GoalOperation::Edit => {
            if next.phase != current.phase || next.blocked_reason != current.blocked_reason {
                return Err("goal edit cannot change phase or blocked reason".to_string());
            }
        }
        GoalOperation::Pause => {
            require_same_definition(current, next, change.operation)?;
            if current.phase != GoalPhase::Active || next.phase != GoalPhase::Paused {
                return Err("goal pause has an invalid phase transition".to_string());
            }
        }
        GoalOperation::Resume => {
            require_same_definition(current, next, change.operation)?;
            let resumable = matches!(
                current.phase,
                GoalPhase::Active | GoalPhase::Paused | GoalPhase::Blocked
            );
            if !resumable
                || next.phase != GoalPhase::Active
                || state.rounds_started >= next.max_goal_rounds
            {
                return Err(
                    "goal resume has an invalid phase transition or exhausted round budget"
                        .to_string(),
                );
            }
        }
        GoalOperation::Complete => {
            require_same_definition(current, next, change.operation)?;
            if current.phase == GoalPhase::Complete || next.phase != GoalPhase::Complete {
                return Err("goal complete has an invalid phase transition".to_string());
            }
        }
        GoalOperation::Block => {
            require_same_definition(current, next, change.operation)?;
            if current.phase != GoalPhase::Active || next.phase != GoalPhase::Blocked {
                return Err("goal block has an invalid phase transition".to_string());
            }
        }
        GoalOperation::Create => {
            return Err("goal create cannot be validated as a current-goal transition".to_string());
        }
        GoalOperation::Clear => {
            return Err("unknown goal snapshot operation".to_string());
        }
    }
    Ok(())
}

/// Return the revision identity carried by a snapshot or tombstone.
pub fn goal_change_ref(change: &GoalChangeMeta) -> GoalRef {
    match change {
        GoalChangeMeta::Clear(clear) => clear.cleared.clone(),
        GoalChangeMeta::Snapshot(snapshot) => snapshot.goal.goal_ref(),
    }
}

/// Validate and apply one decoded change to a mutable accumulator.
pub fn apply_goal_change(state: &mut GoalFoldState, change: &GoalChangeMeta) -> Result<(), String> {
    let r#ref = goal_change_ref(change);
    match change {
        GoalChangeMeta::Clear(clear) => {
            let Some(current) = state.goal.clone() else {
                return Err("goal clear requires a current goal".to_string());
            };
            require_next_revision(&current, &clear.cleared, GoalOperation::Clear)?;
            let Some(updated_at) = state.updated_at else {
                return Err("current goal fold lacks updatedAt".to_string());
            };
            if clear.cleared_at < updated_at {
                return Err(
                    "goal clear timestamp cannot precede the current goal update".to_string(),
                );
            }
            state.goal = None;
            state.rounds_started = 0;
            state.created_at = None;
            state.updated_at = None;
            state.last_ref = Some(r#ref);
            return Ok(());
        }
        GoalChangeMeta::Snapshot(snapshot) => {
            if snapshot.operation == GoalOperation::Create {
                if snapshot.goal.revision != 1
                    || snapshot.goal.phase != GoalPhase::Active
                    || snapshot.rounds_started != 0
                    || (state
                        .goal
                        .as_ref()
                        .is_some_and(|goal| goal.phase != GoalPhase::Complete))
                    || state.seen_goal_ids.contains(&snapshot.goal.id)
                {
                    return Err(
                        "goal create requires a fresh active revision-one goal with zero rounds"
                            .to_string(),
                    );
                }
                state.seen_goal_ids.insert(snapshot.goal.id.clone());
            } else {
                let Some(current) = state.goal.clone() else {
                    return Err(format!(
                        "goal {} requires a current goal",
                        snapshot.operation.as_str()
                    ));
                };
                validate_snapshot_transition(state, snapshot, &current)?;
            }
            state.goal = Some(snapshot.goal.clone());
            state.rounds_started = snapshot.rounds_started;
            state.created_at = Some(snapshot.created_at);
            state.updated_at = Some(snapshot.updated_at);
            state.last_ref = Some(r#ref);
            Ok(())
        }
    }
}

/// Reduced goal-relevant session event projected by the integration layer.
pub enum GoalEvent<'a> {
    /// `goal/change` with its raw JSON payload.
    Change {
        seq: u64,
        data: &'a Value,
    },
    /// `user/message` with goal source attribution fields.
    UserMessage {
        seq: u64,
        source_kind: &'a str,
        goal_id: Option<&'a str>,
        revision: Option<u64>,
        round: Option<u64>,
    },
    Other,
}

/// Apply one session event to the strict durable goal fold.
pub fn apply_goal_event(state: &mut GoalFoldState, event: &GoalEvent) -> Result<(), String> {
    match event {
        GoalEvent::Change { seq, data } => {
            let change = decode_goal_change(data)?;
            let Some(change) = change else {
                return Err(format!(
                    "goal change at session event {seq} has an invalid kind"
                ));
            };
            apply_goal_change(state, &change)
        }
        GoalEvent::UserMessage {
            seq,
            source_kind,
            goal_id,
            revision,
            round,
        } => {
            let Some(source) = goal_source(source_kind, *goal_id, *revision, *round)? else {
                return Ok(());
            };
            let valid = state.goal.as_ref().is_some_and(|current| {
                current.phase == GoalPhase::Active
                    && source.goal_id == current.id
                    && source.revision == current.revision
                    && source.round == state.rounds_started + 1
                    && source.round <= current.max_goal_rounds
            });
            if !valid {
                return Err(format!(
                    "goal round at session event {seq} is not the next admitted round of the active goal"
                ));
            }
            state.rounds_started = source.round;
            Ok(())
        }
        GoalEvent::Other => Ok(()),
    }
}

/// Fold current goal state from a contiguous session event log.
pub fn fold_goal(events: &[GoalEvent]) -> Result<FoldedGoal, String> {
    let mut state = empty_goal_fold_state();
    for event in events {
        apply_goal_event(&mut state, event)?;
    }
    Ok(FoldedGoal {
        goal: state.goal,
        rounds_started: state.rounds_started,
        created_at: state.created_at,
        updated_at: state.updated_at,
        last_ref: state.last_ref,
    })
}

/// The `goal` projection fold (stateVersion 6): failures are retained in
/// `failure` rather than thrown, so the client view remains at the last
/// valid goal.
pub fn apply_goal_projection(
    state: &super::types::GoalProjectionState,
    event: &GoalEvent,
) -> super::types::GoalProjectionState {
    if state.failure.is_some() {
        return state.clone();
    }
    let relevant = matches!(event, GoalEvent::Change { .. })
        || matches!(
            event,
            GoalEvent::UserMessage {
                source_kind: "goal",
                ..
            }
        );
    if !relevant {
        return state.clone();
    }
    let mut folded = GoalFoldState {
        goal: state.current.as_ref().map(|current| current.goal.clone()),
        rounds_started: state
            .current
            .as_ref()
            .map_or(0, |current| current.rounds_started),
        created_at: state.current.as_ref().map(|current| current.created_at),
        updated_at: state.current.as_ref().map(|current| current.updated_at),
        last_ref: None,
        seen_goal_ids: state.seen_goal_ids.iter().cloned().collect(),
    };
    match apply_goal_event(&mut folded, event) {
        Ok(()) => {
            let current = folded.goal.map(|goal| super::types::GoalProjection {
                rounds_started: folded.rounds_started,
                created_at: folded.created_at.unwrap_or(0.0),
                updated_at: folded.updated_at.unwrap_or(0.0),
                goal,
            });
            super::types::GoalProjectionState {
                current,
                seen_goal_ids: folded.seen_goal_ids.into_iter().collect(),
                failure: None,
            }
        }
        Err(message) => {
            let seq = match event {
                GoalEvent::Change { seq, .. } => *seq,
                GoalEvent::UserMessage { seq, .. } => *seq,
                GoalEvent::Other => 0,
            };
            super::types::GoalProjectionState {
                failure: Some(format!(
                    "goal replay failed at session event {seq}: {message}"
                )),
                ..state.clone()
            }
        }
    }
}
