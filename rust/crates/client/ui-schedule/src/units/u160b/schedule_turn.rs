//! Turn-scoped created-task projection used by `ScheduleTurnCard`.
//!
//! The browser definition runs inside ui-conversation's engine. Its observable
//! behavior is deliberately small: remember in-window root calls, pair their
//! successful `schedule_create` results, drop malformed results, and expose the
//! created nodes in settlement order up to a closing sequence.

use std::collections::BTreeMap;

use dsh_client_ui_tool::units::u127a::{ContentBlock, ToolCallHead, ToolResultNode};

use super::create_card_model::{SCHEDULE_CREATE_TOOL, schedule_create_card_model};

/// One in-window root call head, kept to pair with its later result.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleCall {
    pub name: String,
    pub args_raw: String,
    /// Session-log sequence at which the call started.
    pub time: u64,
}

/// Created tasks published against one Turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScheduleTurnData {
    pub created: Vec<ToolResultNode>,
}

/// Turn-local accumulator. It owns no ordering beyond append sequence.
#[derive(Debug, Clone, Default)]
pub struct ScheduleTurnState {
    pub calls: BTreeMap<String, ScheduleCall>,
    pub created: Vec<ToolResultNode>,
}

impl ScheduleTurnState {
    /// Record one tool call head.
    pub fn observe_call(
        &mut self,
        call_id: impl Into<String>,
        name: impl Into<String>,
        args_raw: impl Into<String>,
        time: u64,
    ) {
        self.calls.insert(
            call_id.into(),
            ScheduleCall {
                name: name.into(),
                args_raw: args_raw.into(),
                time,
            },
        );
    }

    /// Pair one successful result. Errors and results that do not narrow to a
    /// complete created task publish nothing, matching the browser definition.
    pub fn observe_result(
        &mut self,
        seq: u64,
        time: u64,
        call_id: &str,
        is_error: bool,
        content: Vec<ContentBlock>,
    ) -> bool {
        if is_error {
            return false;
        }
        let Some(call) = self.calls.get(call_id) else {
            return false;
        };
        if call.name != SCHEDULE_CREATE_TOOL {
            return false;
        }
        let node = ToolResultNode {
            seq,
            time,
            call_id: call_id.to_owned(),
            parent_call_id: None,
            name: call.name.clone(),
            args: dsh_client_ui_tool::units::u127a::ToolArgs::from_text(call.args_raw.clone()),
            call: Some(ToolCallHead {
                name: call.name.clone(),
                args_raw: call.args_raw.clone(),
            }),
            call_time: Some(call.time),
            content,
            is_error: false,
            error: None,
            meta: None,
            sub_calls: Vec::new(),
        };
        if schedule_create_card_model(
            &dsh_client_ui_tool::units::u127a::ToolCallBlock::Result(node.clone()),
            SCHEDULE_CREATE_TOOL,
        )
        .task
        .is_none()
        {
            return false;
        }
        self.created.push(node);
        true
    }
}

/// Created tasks of one Turn up to a bound sequence.
pub fn schedule_tasks_for_closing(
    data: Option<&ScheduleTurnData>,
    seq: u64,
) -> Vec<ToolResultNode> {
    data.map(|data| {
        data.created
            .iter()
            .filter(|created| created.seq <= seq)
            .cloned()
            .collect()
    })
    .unwrap_or_default()
}

/// Select the tasks one completed Turn owns, or `None` when it created none.
pub fn select_schedule_tasks(
    data: Option<&ScheduleTurnData>,
    turn_end_seq: Option<u64>,
    owner_seq: u64,
) -> Option<ScheduleTurnData> {
    let created = schedule_tasks_for_closing(data, turn_end_seq.unwrap_or(owner_seq));
    (!created.is_empty()).then_some(ScheduleTurnData { created })
}

/// Rebuild repeated identical location data when the vector is unchanged.
pub fn build_schedule_turn_location(
    previous: Option<ScheduleTurnData>,
    created: &[ToolResultNode],
) -> ScheduleTurnData {
    if let Some(previous) = previous {
        if previous.created.as_slice() == created {
            return previous;
        }
    }
    ScheduleTurnData {
        created: created.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn created_json() -> Vec<ContentBlock> {
        vec![ContentBlock::Text {
            text: json!({
                "kind":"at",
                "id":"task",
                "title":"Task",
                "prompt":"Prompt",
                "scheduledAt":"2026-01-01T00:00:00Z"
            })
            .to_string(),
        }]
    }

    #[test]
    fn pairs_only_successful_complete_created_tasks() {
        let mut state = ScheduleTurnState::default();
        state.observe_call("call", SCHEDULE_CREATE_TOOL, "{}", 1);
        assert!(state.observe_result(2, 20, "call", false, created_json()));
        assert_eq!(state.created.len(), 1);
        state.observe_call("bad", SCHEDULE_CREATE_TOOL, "{}", 1);
        assert!(!state.observe_result(
            3,
            30,
            "bad",
            false,
            vec![ContentBlock::Text { text: "x".into() }]
        ));
        assert!(!state.observe_result(4, 40, "call", true, created_json()));
    }

    #[test]
    fn closing_sequence_filters_later_settlements() {
        let mut state = ScheduleTurnState::default();
        state.observe_call("a", SCHEDULE_CREATE_TOOL, "{}", 1);
        state.observe_result(4, 40, "a", false, created_json());
        let data = ScheduleTurnData {
            created: state.created,
        };
        assert_eq!(schedule_tasks_for_closing(Some(&data), 3).len(), 0);
        assert_eq!(
            select_schedule_tasks(Some(&data), Some(4), 2)
                .unwrap()
                .created
                .len(),
            1
        );
        assert!(select_schedule_tasks(Some(&data), Some(3), 2).is_none());
    }
}
