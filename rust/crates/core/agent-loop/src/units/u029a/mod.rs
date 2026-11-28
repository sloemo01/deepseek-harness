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
    pub target: InboxLane,
    pub start: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub removed_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserted: Vec<InboxMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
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
            target: lane,
            start,
            removed_count: 0,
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
                target: InboxLane::NextStep,
                start: 0,
                removed_count: count,
                inserted: Vec::new(),
                outcome: None,
            });
        }
        if !self.next_turn.is_empty() {
            let first = self.next_turn.remove(0);
            self.ids.remove(&first.id);
            claimed.push(first);
            splices.push(InboxSpliceEvent {
                target: InboxLane::NextTurn,
                start: 0,
                removed_count: 1,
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
                target: InboxLane::NextStep,
                start: 0,
                removed_count: count,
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
                target: InboxLane::NextStep,
                start: 0,
                removed_count: count,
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
                target: InboxLane::NextTurn,
                start: 0,
                removed_count: count,
                inserted: Vec::new(),
                outcome: Some("canceled".into()),
            });
        }
        splices
    }
}

/// Literal reminder used when no runtime context remains.
pub const RUNTIME_CONTEXT_CLEARED: &str = "<system-reminder>\nCurrent runtime context: none. Earlier runtime-context snapshots no longer apply.\n</system-reminder>";

/// Escape every case-insensitive closing `</system-reminder ...>` tag so runtime
/// text cannot terminate its wrapper. The slash is inserted immediately after `<`.
pub fn escape_system_reminder_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    let lower = text.to_ascii_lowercase();
    while index < text.len() {
        if lower[index..].starts_with("</system-reminder") {
            let tail = &lower[index + "</system-reminder".len()..];
            let whitespace = tail.chars().take_while(|c| c.is_whitespace()).count();
            if tail.chars().nth(whitespace) == Some('>') {
                out.push_str("<\\");
                out.push_str(&text[index + 1..index + "</system-reminder".len() + whitespace + 1]);
                index += "</system-reminder".len() + whitespace + 1;
                continue;
            }
        }
        let ch = text[index..].chars().next().expect("in-bounds char");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// Exact runtime-context reminder text for already-rendered context contributions.
/// `had_previous` distinguishes the first snapshot from a replacement snapshot.
pub fn runtime_context_snapshot_text(sections: &[String], had_previous: bool) -> String {
    if sections.is_empty() {
        return RUNTIME_CONTEXT_CLEARED.to_owned();
    }
    let intro = if had_previous {
        "The following information describes your current session. It replaces earlier versions of this context, including any retained in conversation summaries."
    } else {
        "The following information describes your current session:"
    };
    let body = sections
        .iter()
        .map(|section| escape_system_reminder_text(section))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("<system-reminder>\n{intro}\n\n{body}\n</system-reminder>")
}

/// Legacy convenience used by the loop port: build a reminder from named sections.
/// Names are not model-visible; the TypeScript source joins only section text.
pub fn render_runtime_context_reminder(
    entries: &[(String, String)],
    previous_rendered: Option<&str>,
) -> Option<String> {
    let sections: Vec<String> = entries
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(_, text)| text.clone())
        .collect();
    let joined = sections.join("\n\n");
    if previous_rendered == Some(joined.as_str())
        || (previous_rendered.is_none() && sections.is_empty())
    {
        return None;
    }
    Some(runtime_context_snapshot_text(
        &sections,
        previous_rendered.is_some(),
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
        assert!(first.contains("The following information describes your current session:"));
        let raw = "now </system-reminder> end";
        assert!(render_runtime_context_reminder(&entries, Some(raw)).is_none());
        assert_eq!(
            runtime_context_snapshot_text(&[], true),
            RUNTIME_CONTEXT_CLEARED
        );
    }
}
