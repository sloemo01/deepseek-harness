//! Per-Session Chat view state.

use crate::units::u115a::model::TurnProcessSpec;

/// One manual whole-Turn disclosure choice for a Turn answer generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnProcessViewEntry {
    pub turn: u32,
    pub answer_step: u32,
    pub collapsed: bool,
}

/// Per-Session state shared only by the Chat view and details surface.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatStoreState {
    pub turn_processes: Vec<TurnProcessViewEntry>,
}

impl ChatStoreState {
    /// Store the reader's explicit disclosure choice for the current answer generation.
    pub fn set_turn_process_open(&mut self, turn: u32, answer_step: u32, open: bool) {
        let next = TurnProcessViewEntry {
            turn,
            answer_step,
            collapsed: !open,
        };
        if let Some(index) = self
            .turn_processes
            .iter()
            .position(|entry| entry.turn == turn)
        {
            self.turn_processes[index] = next;
        } else {
            self.turn_processes.push(next);
        }
    }
}

/// Resolve the manual disclosure choice for one Turn.
pub fn stored_turn_process_entry(
    state: &ChatStoreState,
    turn: u32,
) -> Option<TurnProcessViewEntry> {
    state
        .turn_processes
        .iter()
        .copied()
        .find(|entry| entry.turn == turn)
}

/// Whether a foldable Turn's process is open: the reader's choice for the
/// current answer generation wins; otherwise the caller's turn-lifecycle default applies.
pub fn turn_process_open(
    state: &ChatStoreState,
    spec: &TurnProcessSpec,
    default_open: bool,
) -> bool {
    let Some(stored) = stored_turn_process_entry(state, spec.turn) else {
        return default_open;
    };
    if stored.answer_step != spec.answer_step.unwrap_or(0) {
        return default_open;
    }
    !stored.collapsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disclosure_choice_is_scoped_to_answer_generation() {
        let mut state = ChatStoreState::default();
        state.set_turn_process_open(3, 7, false);
        let spec = TurnProcessSpec {
            turn: 3,
            control_anchor_seq: 0,
            process_start_seq: 0,
            answer_anchor_seq: None,
            answer_step: Some(7),
            inline_reasoning: false,
            message_count: 0,
            tool_call_count: 0,
            subagent_count: 0,
        };
        assert!(!turn_process_open(&state, &spec, true));
        let next_answer = TurnProcessSpec {
            answer_step: Some(8),
            ..spec.clone()
        };
        assert!(turn_process_open(&state, &next_answer, true));
    }
}
