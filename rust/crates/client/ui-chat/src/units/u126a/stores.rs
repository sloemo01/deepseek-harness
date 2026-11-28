//! Per-Session Chat view store contract.
//!
//! `u115a` owns the instantiated native store because it also tracks process
//! groups, reasoning rows, and usage dialogs. This module preserves the exact
//! `stores.ts` operations over that state and documents the narrower contract
//! assigned to this unit.

pub use crate::units::u115a::store::{
    ChatStoreState, TurnProcessViewEntry, stored_turn_process_entry, turn_process_open,
};

/// Create the Chat view store state. The native store is a plain value rather
/// than a zustand engine handle; GPUI entities own mutation and notification.
pub fn create_chat_store() -> ChatStoreState {
    ChatStoreState::default()
}

/// Exact reducer for the `setTurnProcessOpen` action.
pub fn set_turn_process_open(state: &mut ChatStoreState, turn: u32, answer_step: u32, open: bool) {
    state.set_turn_process_open(turn, answer_step, open);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::TurnProcessSpec;

    fn spec(turn: u32, answer_step: Option<u32>) -> TurnProcessSpec {
        TurnProcessSpec {
            turn,
            control_anchor_seq: 0,
            process_start_seq: 0,
            answer_anchor_seq: None,
            answer_step,
            inline_reasoning: false,
            message_count: 0,
            tool_call_count: 0,
            subagent_count: 0,
            turn_status: None,
            end_reason: None,
            start_time_ms: None,
            end_time_ms: None,
        }
    }

    #[test]
    fn reader_choice_wins_only_for_same_answer_generation() {
        let mut state = create_chat_store();
        set_turn_process_open(&mut state, 2, 4, false);
        assert!(!turn_process_open(&state, &spec(2, Some(4)), true));
        assert!(turn_process_open(&state, &spec(2, Some(5)), true));
        assert_eq!(
            stored_turn_process_entry(&state, 2).map(|e| e.answer_step),
            Some(4)
        );
    }
}
