//! Linear operation history over `apply_op`. Recording is total — every
//! operation lands in the sequence, focus moves included — and grouped by
//! intent: the operations one gesture or command produced form one entry, so
//! stepping lands on a point the user actually stopped at. Stepping is coarser
//! still across focus: a run of consecutive focus-only entries undoes and
//! redoes as one step.
//!
//! Redoing re-applies the recorded operations; undoing applies the inverses
//! that were captured when they ran, so both directions stay exact. A new
//! entry after an undo drops the redo branch.
//!
//! Two shapes, one implementation. `record`/`step_back`/`step_forward` are
//! pure functions over a plain `History`, which is what an embedder holding
//! its layout in an external store needs; `Sequencer` is a thin mutable
//! wrapper over exactly those functions, for an embedder that would rather
//! hold the state here.

use super::operations::apply_op;
use super::tree::LayoutResult;
use crate::units::u128b::types::{LayoutOp, LayoutState};

/// One recorded intent: its operations, and the operations that undo them all.
#[derive(Clone, PartialEq, Debug)]
pub struct HistoryEntry {
    /// The intent's operations, in application order.
    pub ops: Vec<LayoutOp>,
    /// Already ordered for application: the last operation's inverse comes
    /// first.
    pub inverse: Vec<LayoutOp>,
}

/// A recorded sequence and how much of it is applied. Plain data, safe to
/// store.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct History {
    /// Every recorded entry, redo branch included.
    pub entries: Vec<HistoryEntry>,
    /// How many entries are applied; entries beyond it are the redo branch.
    pub cursor: usize,
}

/// The empty sequence value TypeScript exports as `EMPTY_HISTORY`.
pub const EMPTY_HISTORY: History = History {
    entries: Vec::new(),
    cursor: 0,
};

/// Whether one operation only moves focus; the sequencer collapses runs of
/// these into one undo step.
pub fn is_focus_op(op: &LayoutOp) -> bool {
    op.is_focus_op()
}

/// A history and the state it produced, returned together so neither can
/// drift.
pub struct HistoryStep {
    /// The extended or stepped history.
    pub history: History,
    /// The state after it.
    pub state: LayoutState,
}

/// Whether the entry at `index` only moves focus.
fn is_focus_entry(history: &History, index: usize) -> bool {
    match history.entries.get(index) {
        Some(entry) => entry.ops.iter().all(LayoutOp::is_focus_op),
        None => false,
    }
}

/// Whether any entry is applied.
pub fn can_step_back(history: &History) -> bool {
    history.cursor > 0
}

/// Whether a redo branch remains.
pub fn can_step_forward(history: &History) -> bool {
    history.cursor < history.entries.len()
}

/// The operations a sequence has recorded, redo branch included.
pub fn recorded_ops(history: &History) -> Vec<LayoutOp> {
    history
        .entries
        .iter()
        .flat_map(|entry| entry.ops.clone())
        .collect()
}

/// Apply one intent's operations and record them as one entry, dropping any
/// redo branch first. An intent with no operations records nothing.
///
/// # Errors
/// When an operation is invalid against the state it reaches; nothing is
/// recorded.
pub fn record(
    history: &History,
    state: &LayoutState,
    ops: &[LayoutOp],
) -> LayoutResult<HistoryStep> {
    if ops.is_empty() {
        return Ok(HistoryStep {
            history: history.clone(),
            state: state.clone(),
        });
    }
    let mut next = state.clone();
    let mut inverse: Vec<LayoutOp> = Vec::new();
    for op in ops {
        let result = apply_op(&next, op)?;
        next = result.state;
        // Undo runs the inverses in reverse operation order.
        let mut reversed = result.inverse;
        reversed.extend(inverse);
        inverse = reversed;
    }
    let mut entries = history.entries.clone();
    entries.truncate(history.cursor);
    entries.push(HistoryEntry {
        ops: ops.to_vec(),
        inverse,
    });
    Ok(HistoryStep {
        history: History {
            entries,
            cursor: history.cursor + 1,
        },
        state: next,
    })
}

/// Step back one intent, or one whole run of consecutive focus-only intents.
/// `None` when nothing can be undone.
pub fn step_back(history: &History, state: &LayoutState) -> LayoutResult<Option<HistoryStep>> {
    if !can_step_back(history) {
        return Ok(None);
    }
    let mut count = 1;
    if is_focus_entry(history, history.cursor - 1) {
        while count < history.cursor && is_focus_entry(history, history.cursor - 1 - count) {
            count += 1;
        }
    }
    let mut next = state.clone();
    for entry in history.entries[history.cursor - count..history.cursor]
        .iter()
        .rev()
    {
        for op in &entry.inverse {
            next = apply_op(&next, op)?.state;
        }
    }
    Ok(Some(HistoryStep {
        history: History {
            entries: history.entries.clone(),
            cursor: history.cursor - count,
        },
        state: next,
    }))
}

/// Step forward over the intents the matching step back undid. `None` when
/// nothing can be redone.
pub fn step_forward(history: &History, state: &LayoutState) -> LayoutResult<Option<HistoryStep>> {
    if !can_step_forward(history) {
        return Ok(None);
    }
    let mut count = 1;
    if is_focus_entry(history, history.cursor) {
        while is_focus_entry(history, history.cursor + count) {
            count += 1;
        }
    }
    let mut next = state.clone();
    for entry in &history.entries[history.cursor..history.cursor + count] {
        for op in &entry.ops {
            next = apply_op(&next, op)?.state;
        }
    }
    Ok(Some(HistoryStep {
        history: History {
            entries: history.entries.clone(),
            cursor: history.cursor + count,
        },
        state: next,
    }))
}

/// Layout state plus its history cursor, held here instead of by the embedder.
pub struct Sequencer {
    current: LayoutState,
    recorded: History,
}

impl Sequencer {
    /// Start a sequence over `initial`; the state is never mutated in place.
    pub fn new(initial: LayoutState) -> Self {
        Self {
            current: initial,
            recorded: History::default(),
        }
    }

    /// Current state.
    pub fn state(&self) -> &LayoutState {
        &self.current
    }

    /// The recorded sequence as plain data.
    pub fn history(&self) -> &History {
        &self.recorded
    }

    /// The whole recorded sequence, including a redo branch that is not
    /// applied.
    pub fn ops(&self) -> Vec<LayoutOp> {
        recorded_ops(&self.recorded)
    }

    /// How many recorded entries are currently applied.
    pub fn cursor(&self) -> usize {
        self.recorded.cursor
    }

    /// Whether a step back exists.
    pub fn can_undo(&self) -> bool {
        can_step_back(&self.recorded)
    }

    /// Whether a step forward exists.
    pub fn can_redo(&self) -> bool {
        can_step_forward(&self.recorded)
    }

    /// Apply and record one operation as its own entry, dropping any redo
    /// branch first.
    ///
    /// # Errors
    /// When the operation is invalid against the current state; the sequence
    /// is left untouched.
    pub fn dispatch(&mut self, op: LayoutOp) -> LayoutResult<&LayoutState> {
        self.dispatch_all(&[op])
    }

    /// Apply and record one intent's operations as one entry, dropping any
    /// redo branch first.
    ///
    /// # Errors
    /// When an operation is invalid; the sequence is left untouched.
    pub fn dispatch_all(&mut self, ops: &[LayoutOp]) -> LayoutResult<&LayoutState> {
        let stepped = record(&self.recorded, &self.current, ops)?;
        self.recorded = stepped.history;
        self.current = stepped.state;
        Ok(&self.current)
    }

    /// Step back one intent, or one whole run of consecutive focus-only
    /// intents. Returns false when there is nothing to undo.
    ///
    /// # Errors
    /// When a recorded inverse no longer applies.
    pub fn undo(&mut self) -> LayoutResult<bool> {
        let Some(stepped) = step_back(&self.recorded, &self.current)? else {
            return Ok(false);
        };
        self.recorded = stepped.history;
        self.current = stepped.state;
        Ok(true)
    }

    /// Step forward over the intents the matching undo stepped back. Returns
    /// false when there is nothing to redo.
    ///
    /// # Errors
    /// When a recorded operation no longer applies.
    pub fn redo(&mut self) -> LayoutResult<bool> {
        let Some(stepped) = step_forward(&self.recorded, &self.current)? else {
            return Ok(false);
        };
        self.recorded = stepped.history;
        self.current = stepped.state;
        Ok(true)
    }
}
