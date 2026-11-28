//! Pending tool-result recovery shared by failed live steps, interrupted logs,
//! and fork seeds.
//!
//! Ported from `packages/core/session/src/repair.ts` with the same deterministic
//! sequences, timestamps, wording, error codes, and event payload shapes.

use std::collections::HashMap;

use dsh_core::events::EventEnvelope;
use dsh_core::ids::SessionSeq;
use dsh_prelude::serde_json::{Value, json};

pub const TOOL_NOT_STARTED: &str = "TOOL_NOT_STARTED";
pub const TOOL_OUTCOME_UNKNOWN: &str = "TOOL_OUTCOME_UNKNOWN";

/// Why an open tail turn is being closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenTurnCloseCause {
    Interrupted,
    Forked,
}

impl OpenTurnCloseCause {
    pub fn kind(self) -> &'static str {
        match self {
            Self::Interrupted => "interrupted",
            Self::Forked => "forked",
        }
    }

    fn started_text(self) -> &'static str {
        match self {
            Self::Interrupted => {
                "The tool call was interrupted after it was recorded, but no result was durably recorded. Its outcome is unknown. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly."
            }
            Self::Forked => {
                "The history inherited by this branch records this tool call starting but does not include its result. The parent session may have completed it after the fork point. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly."
            }
        }
    }

    fn not_started_text(self) -> &'static str {
        match self {
            Self::Interrupted => {
                "The tool call was interrupted before the Harness recorded it as started. Retry it if it is still needed."
            }
            Self::Forked => {
                "The history inherited by this branch has no record of this tool call starting. The parent session may have executed it after the fork point. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly."
            }
        }
    }
}

#[derive(Debug, Clone)]
struct PendingCall {
    turn: u64,
    step: u64,
    call_seq: Option<u64>,
}

/// Track unanswered assistant tool requests from one Session's committed events.
///
/// Insertion order is retained separately from lookup so synthetic results are
/// emitted in assistant transcript order, exactly like the TypeScript `Map`.
#[derive(Debug, Clone)]
pub struct ToolCallRecovery {
    cause: OpenTurnCloseCause,
    pending_calls: HashMap<String, PendingCall>,
    pending_order: Vec<String>,
    last: Option<(u64, i64)>,
}

impl Default for ToolCallRecovery {
    fn default() -> Self {
        Self::new(OpenTurnCloseCause::Interrupted)
    }
}

impl ToolCallRecovery {
    pub fn new(cause: OpenTurnCloseCause) -> Self {
        Self {
            cause,
            pending_calls: HashMap::new(),
            pending_order: Vec::new(),
            last: None,
        }
    }

    fn clear_pending(&mut self) {
        self.pending_calls.clear();
        self.pending_order.clear();
    }

    /// Consume the next committed event; closed steps and turn boundaries
    /// discard pending requests.
    pub fn observe(&mut self, event: &EventEnvelope) {
        self.last = Some((event.seq.get(), event.time));
        match event.kind.as_str() {
            "turn/start" | "turn/end" | "step/end" => self.clear_pending(),
            "assistant/message" => {
                let turn = event.data.get("turn").and_then(Value::as_u64).unwrap_or(0);
                let step = event.data.get("step").and_then(Value::as_u64).unwrap_or(0);
                let blocks = event
                    .data
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array);
                if let Some(blocks) = blocks {
                    for block in blocks {
                        if block.get("type").and_then(Value::as_str) == Some("tool-call")
                            && let Some(id) = block.get("id").and_then(Value::as_str)
                        {
                            if !self.pending_calls.contains_key(id) {
                                self.pending_order.push(id.to_owned());
                            }
                            self.pending_calls.insert(
                                id.to_owned(),
                                PendingCall {
                                    turn,
                                    step,
                                    call_seq: None,
                                },
                            );
                        }
                    }
                }
            }
            "tool/call" => {
                if let Some(id) = event.data.get("callId").and_then(Value::as_str)
                    && let Some(entry) = self.pending_calls.get_mut(id)
                {
                    entry.call_seq = Some(event.seq.get());
                }
            }
            "tool/result" => {
                let append = event.surface_op.as_ref().and_then(Value::as_str) == Some("append");
                let call_id = event
                    .data
                    .get("message")
                    .and_then(|m| m.get("source"))
                    .and_then(|s| s.get("callId"))
                    .and_then(Value::as_str)
                    .or_else(|| event.data.get("callId").and_then(Value::as_str));
                if append && let Some(call_id) = call_id {
                    let turn = event.data.get("turn").and_then(Value::as_u64);
                    let step = event.data.get("step").and_then(Value::as_u64);
                    let matched = self
                        .pending_calls
                        .get(call_id)
                        .is_some_and(|entry| Some(entry.turn) == turn && Some(entry.step) == step);
                    if matched {
                        self.pending_calls.remove(call_id);
                        self.pending_order.retain(|id| id != call_id);
                    }
                }
            }
            _ => {}
        }
    }

    /// Build conservative error results in assistant order without changing
    /// tracked state. Sequences follow the latest observed event and timestamps
    /// reuse its time.
    pub fn results(&self) -> Vec<EventEnvelope> {
        let Some((last_seq, time)) = self.last else {
            return Vec::new();
        };
        let mut seq = last_seq + 1;
        let mut results = Vec::new();
        for call_id in self
            .pending_order
            .iter()
            .filter(|id| self.pending_calls.contains_key(*id))
        {
            let pending = self.pending_calls.get(call_id).expect("filtered key");
            let started = pending.call_seq.is_some();
            let text = if started {
                self.cause.started_text()
            } else {
                self.cause.not_started_text()
            };
            let error = if started {
                json!({ "name": "ToolOutcomeUnknownError", "code": TOOL_OUTCOME_UNKNOWN })
            } else {
                json!({ "name": "ToolNotStartedError", "code": TOOL_NOT_STARTED })
            };
            let message_id = format!("{}-tool-result-{call_id}-{seq}", self.cause.kind());
            let data = json!({
                "turn": pending.turn,
                "step": pending.step,
                "message": {
                    "id": message_id,
                    "role": "tool",
                    "toolCallId": call_id,
                    "isError": true,
                    "source": { "kind": "tool", "callId": call_id },
                    "content": [{ "type": "text", "text": text }]
                },
                "error": error
            });
            results.push(EventEnvelope {
                kind: "tool/result".into(),
                seq: SessionSeq::try_from(seq).expect("synthetic seq follows valid input"),
                time,
                data,
                surface_op: Some(json!("append")),
                source_event_seqs: pending.call_seq.map(|call_seq| json!([call_seq])),
                ignorable: None,
            });
            seq += 1;
        }
        results
    }
}

/// Return deterministic synthetic events that close an open tail turn.
/// Unmatched calls receive error results first, followed by an open `step/end`
/// and a cause-specific `turn/end`; sequences continue the log and timestamps
/// reuse the last real event. A balanced or empty log returns no events.
pub fn open_turn_closers(
    events: &[EventEnvelope],
    cause: OpenTurnCloseCause,
) -> Vec<EventEnvelope> {
    let mut open_turn: Option<u64> = None;
    let mut open_step: Option<u64> = None;
    let mut recovery = ToolCallRecovery::new(cause);
    for event in events {
        recovery.observe(event);
        match event.kind.as_str() {
            "turn/start" => {
                open_turn = event.data.get("turn").and_then(Value::as_u64).or(Some(0));
                open_step = None;
            }
            "turn/end" => {
                open_turn = None;
                open_step = None;
            }
            "step/start" => {
                open_step = event.data.get("step").and_then(Value::as_u64).or(Some(0));
            }
            "step/end" => open_step = None,
            _ => {}
        }
    }

    let (Some(turn), Some(last)) = (open_turn, events.last()) else {
        return Vec::new();
    };
    let mut closers = recovery.results();
    let mut seq = last.seq.get() + closers.len() as u64 + 1;
    let time = last.time;
    if let Some(step) = open_step {
        closers.push(EventEnvelope {
            kind: "step/end".into(),
            seq: SessionSeq::try_from(seq).expect("synthetic seq follows valid input"),
            time,
            data: json!({ "turn": turn, "step": step }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        });
        seq += 1;
    }
    closers.push(EventEnvelope {
        kind: "turn/end".into(),
        seq: SessionSeq::try_from(seq).expect("synthetic seq follows valid input"),
        time,
        data: json!({ "turn": turn, "reason": { "kind": cause.kind() } }),
        surface_op: None,
        source_event_seqs: None,
        ignorable: None,
    });
    closers
}

/// Crash-recovery entry point for a persisted log whose tail turn was interrupted.
pub fn interrupted_turn_closers(events: &[EventEnvelope]) -> Vec<EventEnvelope> {
    open_turn_closers(events, OpenTurnCloseCause::Interrupted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(
        kind: &str,
        seq: u64,
        time: i64,
        data: Value,
        surface_op: Option<Value>,
    ) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time,
            data,
            surface_op,
            source_event_seqs: None,
            ignorable: None,
        }
    }

    #[test]
    fn recovers_started_and_not_started_calls_before_boundaries() {
        let events = vec![
            ev("turn/start", 0, 10, json!({ "turn": 1 }), None),
            ev("step/start", 1, 10, json!({ "turn": 1, "step": 1 }), None),
            ev(
                "assistant/message",
                2,
                10,
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": { "content": [
                        { "type": "tool-call", "id": "a" },
                        { "type": "tool-call", "id": "b" }
                    ] }
                }),
                Some(json!("append")),
            ),
            ev(
                "tool/call",
                3,
                10,
                json!({ "callId": "a", "turn": 1, "step": 1 }),
                None,
            ),
        ];
        let closers = interrupted_turn_closers(&events);
        assert_eq!(closers.len(), 4);
        assert_eq!(closers[0].data["message"]["toolCallId"], "a");
        assert_eq!(closers[0].data["error"]["code"], TOOL_OUTCOME_UNKNOWN);
        assert_eq!(closers[0].source_event_seqs, Some(json!([3])));
        assert_eq!(closers[1].data["message"]["toolCallId"], "b");
        assert_eq!(closers[1].data["error"]["code"], TOOL_NOT_STARTED);
        assert_eq!(closers[1].source_event_seqs, None);
        assert_eq!(closers[2].kind, "step/end");
        assert_eq!(closers[3].kind, "turn/end");
        assert!(closers.iter().all(|event| event.time == 10));
        assert_eq!(closers[3].seq.get(), 7);
    }
}
