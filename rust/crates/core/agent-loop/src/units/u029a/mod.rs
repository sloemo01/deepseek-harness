//! Agent loop inbox semantics, runtime-context reminders, and live assistant-stream lifecycle.
//!
//! Ported from `packages/core/agent-loop/src/{inbox,runtime-context,assistant-stream,constants}.ts`
//! and integrated alongside the turn/step driver in `crate::{AgentLoop, contracts}`.

use std::collections::HashSet;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Default maximum parallel tool calls per batch (`constants.ts`).
pub const DEFAULT_MAX_PARALLEL_TOOL_CALLS: usize = 10;

/// Identified user message held in the agent inbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InboxMessage {
    pub id: String,
    pub content: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Inbox lane (`nextTurn` vs `nextStep`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub enum InboxLane {
    NextTurn,
    NextStep,
}

/// Normalized `agent/inbox/spliced` session event payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InboxSpliceEvent {
    pub lane: InboxLane,
    pub start: usize,
    pub delete_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserted: Vec<InboxMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

/// Two-lane ordered inbox (`nextTurn`, `nextStep`) enforcing unique `MessageId`s across both lanes.
#[derive(Debug, Clone, Default)]
pub struct AgentInbox {
    next_turn: Vec<InboxMessage>,
    next_step: Vec<InboxMessage>,
    ids: HashSet<String>,
}

impl AgentInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn next_turn(&self) -> &[InboxMessage] {
        &self.next_turn
    }

    pub fn next_step(&self) -> &[InboxMessage] {
        &self.next_step
    }

    pub fn is_empty(&self) -> bool {
        self.next_turn.is_empty() && self.next_step.is_empty()
    }

    /// Insert a message into the chosen lane, rejecting duplicate `MessageId`s across both lanes.
    pub fn insert(
        &mut self,
        lane: InboxLane,
        message: InboxMessage,
    ) -> Result<InboxSpliceEvent, String> {
        if !self.ids.insert(message.id.clone()) {
            return Err(format!("duplicate inbox message id: {}", message.id));
        }
        let target = match lane {
            InboxLane::NextTurn => &mut self.next_turn,
            InboxLane::NextStep => &mut self.next_step,
        };
        let start = target.len();
        target.push(message.clone());
        Ok(InboxSpliceEvent {
            lane,
            start,
            delete_count: 0,
            inserted: vec![message],
            outcome: None,
        })
    }

    /// Atomically claim all `nextStep` messages plus at most one `nextTurn` prompt at a turn boundary.
    pub fn claim_turn_boundary(&mut self) -> (Vec<InboxMessage>, Vec<InboxSpliceEvent>) {
        let mut claimed = Vec::new();
        let mut splices = Vec::new();
        if !self.next_step.is_empty() {
            let count = self.next_step.len();
            for m in self.next_step.drain(..) {
                self.ids.remove(&m.id);
                claimed.push(m);
            }
            splices.push(InboxSpliceEvent {
                lane: InboxLane::NextStep,
                start: 0,
                delete_count: count,
                inserted: Vec::new(),
                outcome: None,
            });
        }
        if !self.next_turn.is_empty() {
            let first = self.next_turn.remove(0);
            self.ids.remove(&first.id);
            claimed.push(first);
            splices.push(InboxSpliceEvent {
                lane: InboxLane::NextTurn,
                start: 0,
                delete_count: 1,
                inserted: Vec::new(),
                outcome: None,
            });
        }
        (claimed, splices)
    }

    /// Between steps, claim only `nextStep` messages.
    pub fn claim_next_step(&mut self) -> (Vec<InboxMessage>, Option<InboxSpliceEvent>) {
        if self.next_step.is_empty() {
            return (Vec::new(), None);
        }
        let count = self.next_step.len();
        let mut claimed = Vec::with_capacity(count);
        for m in self.next_step.drain(..) {
            self.ids.remove(&m.id);
            claimed.push(m);
        }
        (
            claimed,
            Some(InboxSpliceEvent {
                lane: InboxLane::NextStep,
                start: 0,
                delete_count: count,
                inserted: Vec::new(),
                outcome: None,
            }),
        )
    }

    /// Clear `nextStep` before `nextTurn`, emitting canceled splice events.
    pub fn clear(&mut self) -> Vec<InboxSpliceEvent> {
        let mut splices = Vec::new();
        if !self.next_step.is_empty() {
            let count = self.next_step.len();
            for m in self.next_step.drain(..) {
                self.ids.remove(&m.id);
            }
            splices.push(InboxSpliceEvent {
                lane: InboxLane::NextStep,
                start: 0,
                delete_count: count,
                inserted: Vec::new(),
                outcome: Some("canceled".into()),
            });
        }
        if !self.next_turn.is_empty() {
            let count = self.next_turn.len();
            for m in self.next_turn.drain(..) {
                self.ids.remove(&m.id);
            }
            splices.push(InboxSpliceEvent {
                lane: InboxLane::NextTurn,
                start: 0,
                delete_count: count,
                inserted: Vec::new(),
                outcome: Some("canceled".into()),
            });
        }
        splices
    }
}

/// Escape closing `</system-reminder>` tags so user/runtime text cannot break out of the wrapper.
pub fn escape_system_reminder_text(text: &str) -> String {
    text.replace("</system-reminder>", "<\\/system-reminder>")
}

/// Format a runtime-context snapshot wrapped in `<system-reminder>`, returning `None`
/// if the rendered entries are unchanged from `previous_rendered`.
pub fn render_runtime_context_reminder(
    entries: &[(String, String)],
    previous_rendered: Option<&str>,
) -> Option<String> {
    let body: Vec<String> = entries
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(name, text)| format!("[{name}]\n{}", escape_system_reminder_text(text.trim())))
        .collect();
    if body.is_empty() {
        return None;
    }
    let joined = body.join("\n\n");
    if previous_rendered == Some(joined.as_str()) {
        return None;
    }
    let preamble = if previous_rendered.is_none() {
        "Current runtime context:"
    } else {
        "Updated runtime context:"
    };
    Some(format!(
        "<system-reminder>\n{preamble}\n\n{joined}\n</system-reminder>"
    ))
}

/// Outcome of a live assistant-stream attempt (`agent/assistant-stream end`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum AssistantStreamOutcome {
    Committed { event_type: String, seq: u64 },
    Abandoned,
}

/// Monotone-revision live stream frame tracker per attached Agent lifecycle.
#[derive(Debug, Default)]
pub struct AssistantStreamTracker {
    revision: u64,
    active_index: Option<u64>,
}

impl AssistantStreamTracker {
    pub fn start_attempt(&mut self) -> u64 {
        self.revision += 1;
        self.active_index = Some(0);
        self.revision
    }

    pub fn next_chunk_index(&mut self) -> Option<(u64, u64)> {
        let idx = self.active_index?;
        self.active_index = Some(idx + 1);
        Some((self.revision, idx))
    }

    pub fn end_attempt(
        &mut self,
        outcome: AssistantStreamOutcome,
    ) -> Option<(u64, AssistantStreamOutcome)> {
        self.active_index.take()?;
        Some((self.revision, outcome))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn inbox_turn_claim_and_clear_order() {
        let mut inbox = AgentInbox::new();
        inbox
            .insert(
                InboxLane::NextTurn,
                InboxMessage {
                    id: "m1".into(),
                    content: json!("t1"),
                    source: None,
                },
            )
            .unwrap();
        inbox
            .insert(
                InboxLane::NextTurn,
                InboxMessage {
                    id: "m2".into(),
                    content: json!("t2"),
                    source: None,
                },
            )
            .unwrap();
        inbox
            .insert(
                InboxLane::NextStep,
                InboxMessage {
                    id: "s1".into(),
                    content: json!("steer"),
                    source: None,
                },
            )
            .unwrap();
        // Duplicate id across lanes rejected.
        assert!(
            inbox
                .insert(
                    InboxLane::NextStep,
                    InboxMessage {
                        id: "m1".into(),
                        content: json!("dup"),
                        source: None,
                    },
                )
                .is_err()
        );

        let (claimed, splices) = inbox.claim_turn_boundary();
        assert_eq!(claimed.len(), 2);
        assert_eq!(claimed[0].id, "s1");
        assert_eq!(claimed[1].id, "m1");
        assert_eq!(splices.len(), 2);
        assert_eq!(inbox.next_turn().len(), 1);

        let cleared = inbox.clear();
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0].outcome.as_deref(), Some("canceled"));
        assert!(inbox.is_empty());
    }

    #[test]
    fn runtime_context_escapes_closing_tag_and_dedups() {
        let entries = vec![("time".into(), "now </system-reminder> end".into())];
        let first = render_runtime_context_reminder(&entries, None).unwrap();
        assert!(first.contains("<\\/system-reminder>"));
        assert!(first.contains("Current runtime context:"));
        let raw = "[time]\nnow <\\/system-reminder> end";
        assert!(render_runtime_context_reminder(&entries, Some(raw)).is_none());
    }
}
