//! Turn-scoped created-task projection for the `schedule_create` card, ported
//! from `schedule-turn.ts`.
//!
//! The oracle is a `ConversationNodeDefinition`: the conversation engine
//! routes session events through `match`/`start`/`update` and publishes the
//! accumulated created tasks against their Turn through `buildLocationData`.
//! The native conversation engine lane owns that routing; this module ports
//! the definition's exact logic as pure functions over a narrow event facade
//! ([`SessionSurfaceEvent`]), plus the [`ScheduleTurnTracker`] convenience
//! that plays the engine's role for one session event stream. The card renders
//! through ui-chat's `conversation.chat.turnTail` list seat; the integration
//! obligations are documented in `super::composition`.

use std::collections::BTreeMap;

use super::create_card::schedule_create_card_model;
use super::tool_block::{CallHead, ResultContent, ToolBlock, ToolResultBlock};

/// Wire Tool name whose settled result carries one created task.
pub const SCHEDULE_CREATE_TOOL: &str = "schedule_create";

/// Turn-data key the definition publishes under (the oracle's
/// `ConversationTurnDataMap['schedule-created']`).
pub const SCHEDULE_CREATED_KEY: &str = "schedule-created";

/// The session events this definition routes, narrowed to the fields it reads.
///
/// Cross-lane facade: the session/conversation lane converts durable event
/// envelopes into these values. `append_surface` is the oracle's
/// `isAppendSurfaceEvent` narrowing already applied.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionSurfaceEvent {
    /// A Turn opened.
    TurnStart {
        /// Event sequence.
        seq: u64,
        /// Turn number.
        turn: u64,
    },
    /// A root Tool call started in one Turn.
    ToolCall {
        /// Event sequence.
        seq: u64,
        /// Turn number.
        turn: u64,
        /// The call's own identity.
        call_id: String,
        /// Wire Tool name.
        name: String,
        /// Raw argument text.
        arguments: String,
    },
    /// A Tool result settled in one Turn.
    ToolResult {
        /// Event sequence.
        seq: u64,
        /// Event time.
        time: i64,
        /// Turn number.
        turn: u64,
        /// The call this result settles (`message.source.callId`).
        call_id: String,
        /// Result content blocks.
        content: Vec<ResultContent>,
        /// `message.isError`.
        is_error: bool,
        /// Whether the event reached the append surface.
        append_surface: bool,
    },
}

/// The role one event plays for its Turn, the oracle's `match` result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchRole {
    /// Opens the Turn's accumulator.
    Start,
    /// Folds into the Turn's accumulator.
    Update,
}

/// Route one event exactly as the definition's `match` does.
///
/// Returns the Turn the event belongs to and its role, or `None` for events
/// this definition does not consume: a `tool/result` outside the append
/// surface never reaches the projection.
pub fn match_event(event: &SessionSurfaceEvent) -> Option<(u64, MatchRole)> {
    match event {
        SessionSurfaceEvent::TurnStart { turn, .. } => Some((*turn, MatchRole::Start)),
        SessionSurfaceEvent::ToolCall { turn, .. } => Some((*turn, MatchRole::Update)),
        SessionSurfaceEvent::ToolResult {
            turn,
            append_surface,
            ..
        } => append_surface.then_some((*turn, MatchRole::Update)),
    }
}

/// One in-window root call head, kept to build its result node.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleCall {
    /// Wire Tool name.
    pub name: String,
    /// Raw argument text.
    pub args_raw: String,
    /// The call event's sequence (the oracle keeps it as the node's `callTime`).
    pub time: u64,
}

/// Turn-local `schedule_create` accumulator state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScheduleTurnState {
    /// The Turn this state accumulates.
    pub turn: u64,
    /// In-window root call heads by call id.
    pub calls: BTreeMap<String, ScheduleCall>,
    /// Created-task result nodes in settlement order.
    pub created: Vec<ToolResultBlock>,
}

/// Immutable created-task facts published against one Turn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScheduleTurnData {
    /// `schedule_create` results settled in this Turn, in settlement order.
    pub created: Vec<ToolResultBlock>,
}

/// Open the accumulator, the definition's `start`.
pub fn start_state(turn: u64) -> ScheduleTurnState {
    ScheduleTurnState {
        turn,
        calls: BTreeMap::new(),
        created: Vec::new(),
    }
}

/// Build the card's result node for one settled root call, or `None` when the
/// result is not a complete created task. Malformed and failed results fall
/// through: with no task identity the Turn tail renders no card.
fn created_task(
    seq: u64,
    time: i64,
    call_id: &str,
    content: &[ResultContent],
    is_error: bool,
    call: &ScheduleCall,
) -> Option<ToolResultBlock> {
    // A failed creation names no task, so its Turn renders no card.
    if is_error {
        return None;
    }
    let settled = ToolResultBlock {
        seq,
        time,
        call_id: call_id.to_owned(),
        name: call.name.clone(),
        call: Some(CallHead {
            name: call.name.clone(),
            args_raw: call.args_raw.clone(),
        }),
        call_time: call.time,
        content: content.to_vec(),
        is_error: false,
    };
    (schedule_create_card_model(&ToolBlock::Settled(settled.clone()), SCHEDULE_CREATE_TOOL)
        .task
        .is_some())
    .then_some(settled)
}

/// Fold one event into the accumulator, the definition's `update`.
pub fn update_state(
    mut state: ScheduleTurnState,
    event: &SessionSurfaceEvent,
) -> ScheduleTurnState {
    match event {
        SessionSurfaceEvent::ToolCall {
            seq,
            call_id,
            name,
            arguments,
            ..
        } => {
            state.calls.insert(
                call_id.clone(),
                ScheduleCall {
                    name: name.clone(),
                    args_raw: arguments.clone(),
                    time: *seq,
                },
            );
            state
        }
        SessionSurfaceEvent::ToolResult {
            seq,
            time,
            call_id,
            content,
            is_error,
            ..
        } => {
            let Some(call) = state.calls.get(call_id) else {
                return state;
            };
            if call.name != SCHEDULE_CREATE_TOOL {
                return state;
            }
            if let Some(node) = created_task(*seq, *time, call_id, content, *is_error, call) {
                state.created.push(node);
            }
            state
        }
        SessionSurfaceEvent::TurnStart { .. } => state,
    }
}

/// Created tasks of one Turn up to a bound sequence.
///
/// The Conversation Location index owns Turn membership before this runs, so
/// tasks cannot spill across Turns.
pub fn schedule_tasks_for_closing(
    data: Option<&ScheduleTurnData>,
    seq: u64,
) -> Vec<ToolResultBlock> {
    match data {
        None => Vec::new(),
        Some(data) => data
            .created
            .iter()
            .filter(|created| created.seq <= seq)
            .cloned()
            .collect(),
    }
}

/// Select the tasks one Turn created, for the Turn-tail list entry to render.
///
/// The bounded sequence is the Turn's own end, not the closing Assistant text:
/// a Turn whose last text response precedes a `schedule_create` settlement
/// still owns that creation when it ends on a failed request or a user stop.
/// A Turn without a recorded end falls back to the owner's own sequence.
///
/// Returns `None` when the Turn created none, exactly like the oracle's null.
pub fn select_schedule_tasks(
    data: Option<&ScheduleTurnData>,
    turn_end_seq: Option<u64>,
    owner_seq: u64,
) -> Option<ScheduleTurnData> {
    let created = schedule_tasks_for_closing(data, turn_end_seq.unwrap_or(owner_seq));
    (!created.is_empty()).then_some(ScheduleTurnData { created })
}

/// Turn-local accumulator over one session event stream, playing the
/// conversation engine's routing for the consumers that do not run inside it.
#[derive(Debug, Default)]
pub struct ScheduleTurnTracker {
    states: BTreeMap<u64, ScheduleTurnState>,
}

impl ScheduleTurnTracker {
    /// Empty tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Route and fold one event; events the definition does not consume are
    /// dropped exactly like the engine dropping a `null` match.
    pub fn handle(&mut self, event: &SessionSurfaceEvent) {
        let Some((turn, role)) = match_event(event) else {
            return;
        };
        match role {
            MatchRole::Start => {
                self.states.insert(turn, start_state(turn));
            }
            MatchRole::Update => {
                if let Some(state) = self.states.remove(&turn) {
                    self.states.insert(turn, update_state(state, event));
                }
            }
        }
    }

    /// The published created-task data of one Turn, the definition's
    /// `buildLocationData` value for the `turn` scope.
    pub fn turn_data(&self, turn: u64) -> Option<ScheduleTurnData> {
        self.states.get(&turn).map(|state| ScheduleTurnData {
            created: state.created.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(
        seq: u64,
        turn: u64,
        call_id: &str,
        name: &str,
        arguments: &str,
    ) -> SessionSurfaceEvent {
        SessionSurfaceEvent::ToolCall {
            seq,
            turn,
            call_id: call_id.into(),
            name: name.into(),
            arguments: arguments.into(),
        }
    }

    fn result(
        seq: u64,
        turn: u64,
        call_id: &str,
        text: &str,
        is_error: bool,
    ) -> SessionSurfaceEvent {
        SessionSurfaceEvent::ToolResult {
            seq,
            time: seq as i64,
            turn,
            call_id: call_id.into(),
            content: vec![ResultContent::Text(text.into())],
            is_error,
            append_surface: true,
        }
    }

    const TASK: &str = r#"{"id":"t1","kind":"at","title":"Deploy","prompt":"Deploy now","scheduledAt":"2026-10-01T15:00:00.000Z"}"#;

    #[test]
    fn accumulates_created_tasks_in_settlement_order() {
        let mut tracker = ScheduleTurnTracker::new();
        tracker.handle(&SessionSurfaceEvent::TurnStart { seq: 1, turn: 1 });
        tracker.handle(&call(2, 1, "c1", "schedule_create", "{}"));
        tracker.handle(&call(3, 1, "c2", "schedule_create", "{}"));
        tracker.handle(&result(4, 1, "c1", TASK, false));
        tracker.handle(&result(5, 1, "c2", TASK, false));
        let data = tracker.turn_data(1).unwrap();
        assert_eq!(data.created.len(), 2);
        assert_eq!(data.created[0].call_id, "c1");
        assert_eq!(data.created[1].call_id, "c2");
        assert_eq!(data.created[0].name, "schedule_create");
        assert_eq!(data.created[0].call_time, 2);
    }

    #[test]
    fn ignores_failed_malformed_and_foreign_results() {
        let mut tracker = ScheduleTurnTracker::new();
        tracker.handle(&SessionSurfaceEvent::TurnStart { seq: 1, turn: 1 });
        tracker.handle(&call(2, 1, "c1", "schedule_create", "{}"));
        tracker.handle(&call(3, 1, "c2", "schedule_create", "{}"));
        tracker.handle(&call(4, 1, "c3", "bash", "{}"));
        tracker.handle(&result(5, 1, "c1", TASK, true)); // error: no card
        tracker.handle(&result(6, 1, "c2", "not json", false)); // malformed: no card
        tracker.handle(&result(7, 1, "c3", TASK, false)); // foreign tool: no card
        tracker.handle(&result(8, 1, "c4", TASK, false)); // unknown call: no card
        assert!(tracker.turn_data(1).unwrap().created.is_empty());
    }

    #[test]
    fn result_outside_append_surface_never_matches() {
        let event = SessionSurfaceEvent::ToolResult {
            seq: 2,
            time: 2,
            turn: 1,
            call_id: "c1".into(),
            content: vec![],
            is_error: false,
            append_surface: false,
        };
        assert_eq!(match_event(&event), None);
    }

    #[test]
    fn closing_binds_settlements_by_sequence() {
        let node = |seq: u64| ToolResultBlock {
            seq,
            time: seq as i64,
            call_id: "c".into(),
            name: SCHEDULE_CREATE_TOOL.into(),
            call: None,
            call_time: 0,
            content: vec![],
            is_error: false,
        };
        let data = ScheduleTurnData {
            created: vec![node(3), node(7), node(9)],
        };
        assert_eq!(schedule_tasks_for_closing(Some(&data), 7).len(), 2);
        assert_eq!(schedule_tasks_for_closing(Some(&data), u64::MAX).len(), 3);
        assert!(schedule_tasks_for_closing(None, u64::MAX).is_empty());
        // The Turn end wins over the owner sequence; without an end the
        // owner's own sequence binds.
        assert_eq!(
            select_schedule_tasks(Some(&data), Some(7), 100)
                .unwrap()
                .created
                .len(),
            2
        );
        assert_eq!(
            select_schedule_tasks(Some(&data), None, 8)
                .unwrap()
                .created
                .len(),
            2
        );
        assert!(select_schedule_tasks(Some(&data), Some(1), 100).is_none());
        assert!(select_schedule_tasks(None, None, 100).is_none());
    }

    #[test]
    fn update_without_start_is_dropped() {
        let mut tracker = ScheduleTurnTracker::new();
        tracker.handle(&call(2, 1, "c1", "schedule_create", "{}"));
        assert!(tracker.turn_data(1).is_none());
    }
}
