//! FIFO control operations for one child agent.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SubagentControl {
    Pause { reason: Option<String> },
    Resume { message: Option<String> },
    Steer { message: String },
    Cancel { reason: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlApplyResult {
    Applied,
    Queued,
    RejectedTerminal,
}

/// Control state is owned by one manager instance; no hidden process-global current agent.
#[derive(Default)]
pub struct SubagentControlQueue {
    queue: VecDeque<SubagentControl>,
    terminal: bool,
}

impl SubagentControlQueue {
    pub fn push(&mut self, control: SubagentControl, active: bool) -> ControlApplyResult {
        if self.terminal {
            return ControlApplyResult::RejectedTerminal;
        }
        if matches!(control, SubagentControl::Cancel { .. }) {
            self.terminal = true;
        }
        if active {
            ControlApplyResult::Applied
        } else {
            self.queue.push_back(control);
            ControlApplyResult::Queued
        }
    }
    pub fn pop(&mut self) -> Option<SubagentControl> {
        self.queue.pop_front()
    }
    pub fn len(&self) -> usize {
        self.queue.len()
    }
    pub fn clear(&mut self) {
        self.queue.clear()
    }
}
