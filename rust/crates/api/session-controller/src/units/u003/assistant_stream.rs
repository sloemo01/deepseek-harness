//! Web presentation fold joining transient Assistant frames to durable v2 settlements.
//!
//! Ported from `client/sessions/assistant-stream.ts`; the compact stream
//! expansion semantics are reproduced locally because the LLM migration unit
//! owns the authoritative stream record type.

use super::events::{AssistantLiveChunkEvent, SessionEventLikeEntry};
use super::wire::{
    AssistantCommitEventType, LlmAttemptId, SessionAssistantStreamBaseline,
    SessionAssistantStreamFrame, SessionWireEvent,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug)]
struct ActiveAttempt {
    attempt_id: LlmAttemptId,
    started_after_seq: i64,
    turn: u32,
    step: u32,
    next_index: u64,
}

#[derive(Clone, Debug)]
struct RetainedAttempt {
    attempt_id: LlmAttemptId,
    turn: u32,
    step: u32,
}

/// One Web publication decision from the assistant stream fold.
#[derive(Clone, Debug)]
pub enum ClientAssistantStreamResult {
    Publish {
        entry: SessionWireEvent,
        retire_attempt_id: Option<LlmAttemptId>,
    },
    Settlement {
        attempt_id: LlmAttemptId,
        entry: SessionWireEvent,
    },
    Abandonment {
        attempt_id: LlmAttemptId,
    },
    Transient {
        entry: SessionEventLikeEntry,
    },
    Rebaseline,
}

/// Keeps transient Assistant presentation behind one settlement-aware fold.
#[derive(Clone, Debug, Default)]
pub struct ClientAssistantStream {
    active_attempt: Option<ActiveAttempt>,
    retained_attempt: Option<RetainedAttempt>,
    pending: BTreeMap<i64, SessionWireEvent>,
    published_seqs: HashSet<i64>,
    durable_cursor: i64,
    transient_in_gap: u32,
}

impl ClientAssistantStream {
    pub fn new() -> Self {
        Self {
            durable_cursor: -1,
            ..Self::default()
        }
    }

    /// Replace the durable Web window and adopt an optional reconnect baseline.
    pub fn replace(
        &mut self,
        entries: &[SessionEventLikeEntry],
        baseline: Option<&SessionAssistantStreamBaseline>,
    ) -> Vec<SessionEventLikeEntry> {
        self.pending.clear();
        self.transient_in_gap = 0;
        self.active_attempt = baseline
            .and_then(|baseline| baseline.active_attempt.as_ref())
            .map(|opening| ActiveAttempt {
                attempt_id: opening.attempt_id.clone(),
                started_after_seq: opening.started_after_seq,
                turn: opening.turn,
                step: opening.step,
                next_index: opening.next_index,
            });
        self.retained_attempt = None;
        let mut visible = entries.to_vec();
        self.published_seqs = visible
            .iter()
            .filter_map(|entry| entry.as_event().map(|event| event.seq))
            .collect();
        self.durable_cursor = visible.iter().fold(-1_i64, |cursor, entry| {
            cursor.max(entry.seq().ceil() as i64)
        });
        if let Some(opening) = baseline.and_then(|baseline| baseline.active_attempt.as_ref()) {
            for (index, member) in expand_assistant_stream(&opening.stream)
                .into_iter()
                .enumerate()
            {
                self.transient_in_gap += 1;
                visible.push(SessionEventLikeEntry::Transient(
                    AssistantLiveChunkEvent::new(
                        self.durable_cursor as f64 + 1.0
                            - 1.0 / (self.transient_in_gap as f64 + 1.0),
                        member.time,
                        opening.attempt_id.clone(),
                        opening.turn,
                        opening.step,
                        member.chunk,
                    ),
                ));
                if index as u64 + 1 >= opening.next_index {
                    break;
                }
            }
        }
        visible
    }

    /// Stage one durable v2 settlement while its matching live attempt is open.
    pub fn accept_durable(
        &mut self,
        entry: SessionWireEvent,
    ) -> Option<ClientAssistantStreamResult> {
        self.durable_cursor = self.durable_cursor.max(entry.seq);
        self.transient_in_gap = 0;
        if is_assistant_settlement(&entry) && self.attempt_for_settlement(&entry).is_some() {
            if self.pending.contains_key(&entry.seq) {
                return Some(ClientAssistantStreamResult::Rebaseline);
            }
            self.pending.insert(entry.seq, entry);
            return None;
        }
        Some(self.publish(entry))
    }

    /// Fold one dense transient frame and release its named durable settlement.
    pub fn accept_frame(
        &mut self,
        frame: SessionAssistantStreamFrame,
    ) -> Option<ClientAssistantStreamResult> {
        match frame {
            SessionAssistantStreamFrame::Start {
                attempt_id,
                started_after_seq,
                turn,
                step,
                ..
            } => {
                if self.active_attempt.is_some()
                    || self.retained_attempt.is_some()
                    || !self.pending.is_empty()
                {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                }
                self.pending.clear();
                self.active_attempt = Some(ActiveAttempt {
                    attempt_id,
                    started_after_seq,
                    turn,
                    step,
                    next_index: 0,
                });
                None
            }
            SessionAssistantStreamFrame::Chunk {
                attempt_id,
                index,
                time,
                chunk,
                ..
            } => {
                let attempt = self.active_attempt.as_mut()?;
                if attempt.attempt_id != attempt_id {
                    return None;
                }
                if index != attempt.next_index {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                }
                attempt.next_index += 1;
                self.transient_in_gap += 1;
                Some(ClientAssistantStreamResult::Transient {
                    entry: SessionEventLikeEntry::Transient(AssistantLiveChunkEvent::new(
                        self.durable_cursor as f64 + 1.0
                            - 1.0 / (self.transient_in_gap as f64 + 1.0),
                        time,
                        attempt_id,
                        attempt.turn,
                        attempt.step,
                        chunk,
                    )),
                })
            }
            SessionAssistantStreamFrame::End {
                attempt_id,
                index,
                outcome,
                ..
            } => {
                let attempt = self.active_attempt.take()?;
                if attempt.attempt_id != attempt_id {
                    self.active_attempt = Some(attempt);
                    return None;
                }
                if index != attempt.next_index {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                }
                let (event_type, seq) = match outcome {
                    super::wire::AssistantStreamOutcome::Abandoned => {
                        return if self.pending.is_empty() {
                            Some(ClientAssistantStreamResult::Abandonment {
                                attempt_id: attempt.attempt_id,
                            })
                        } else {
                            Some(ClientAssistantStreamResult::Rebaseline)
                        };
                    }
                    super::wire::AssistantStreamOutcome::Committed { event_type, seq } => {
                        (event_type, seq)
                    }
                };
                if self.published_seqs.contains(&seq) {
                    return None;
                }
                let entry = self.pending.get(&seq).cloned();
                let Some(entry) = entry else {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                };
                let expected_type = match event_type {
                    AssistantCommitEventType::Message => "assistant/message",
                    AssistantCommitEventType::Attempt => "assistant/attempt",
                };
                if entry.event_type != expected_type {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                }
                self.pending.remove(&seq);
                if entry.event_type == "assistant/message"
                    && entry.data.get("interrupted") != Some(&Value::Bool(true))
                {
                    self.retained_attempt = Some(RetainedAttempt {
                        attempt_id: attempt.attempt_id,
                        turn: attempt.turn,
                        step: attempt.step,
                    });
                    return Some(self.publish(entry));
                }
                self.published_seqs.insert(entry.seq);
                Some(ClientAssistantStreamResult::Settlement {
                    attempt_id: attempt.attempt_id,
                    entry,
                })
            }
        }
    }

    fn attempt_for_settlement(&self, event: &SessionWireEvent) -> Option<&ActiveAttempt> {
        let attempt = self.active_attempt.as_ref()?;
        let surface_append = event.surface_op.as_ref().and_then(Value::as_str) == Some("append");
        let turn = event.data.get("turn").and_then(Value::as_u64)? as u32;
        let step = event.data.get("step").and_then(Value::as_u64)? as u32;
        if (event.event_type == "assistant/message" && !surface_append)
            || event.seq <= attempt.started_after_seq
            || attempt.turn != turn
            || attempt.step != step
        {
            return None;
        }
        Some(attempt)
    }

    fn publish(&mut self, entry: SessionWireEvent) -> ClientAssistantStreamResult {
        self.published_seqs.insert(entry.seq);
        if let Some(retained) = self.retained_attempt.clone() {
            let turn = entry
                .data
                .get("turn")
                .and_then(Value::as_u64)
                .map(|value| value as u32);
            let step = entry
                .data
                .get("step")
                .and_then(Value::as_u64)
                .map(|value| value as u32);
            if entry.event_type == "step/end"
                && turn == Some(retained.turn)
                && step == Some(retained.step)
            {
                self.retained_attempt = None;
                return ClientAssistantStreamResult::Publish {
                    entry,
                    retire_attempt_id: Some(retained.attempt_id),
                };
            }
        }
        ClientAssistantStreamResult::Publish {
            entry,
            retire_attempt_id: None,
        }
    }
}

fn is_assistant_settlement(event: &SessionWireEvent) -> bool {
    event.event_type == "assistant/message" || event.event_type == "assistant/attempt"
}

struct TimedChunk {
    time: i64,
    chunk: Value,
}

/// Expand compact Assistant stream records into timed chunks. Invalid or
/// foreign records are skipped here; validation belongs to the LLM owner.
fn expand_assistant_stream(stream: &[Value]) -> Vec<TimedChunk> {
    let mut chunks = Vec::new();
    for record in stream {
        let Some(record_type) = record.get("type").and_then(Value::as_str) else {
            continue;
        };
        if record_type == "chunk" {
            let Some(time) = record.get("time").and_then(Value::as_i64) else {
                continue;
            };
            if let Some(chunk) = record.get("chunk").cloned() {
                chunks.push(TimedChunk { time, chunk });
            }
            continue;
        }
        let Some(time0) = record.get("time0").and_then(Value::as_i64) else {
            continue;
        };
        let Some(index) = record.get("index").and_then(Value::as_u64) else {
            continue;
        };
        let members_key = if record_type == "tool-call-chunks" {
            "args"
        } else {
            "texts"
        };
        let Some(members) = record.get(members_key).and_then(Value::as_array) else {
            continue;
        };
        let empty = Vec::new();
        let dt = record.get("dt").and_then(Value::as_array).unwrap_or(&empty);
        let mut time = time0;
        for (member_index, member) in members.iter().enumerate() {
            if member_index > 0 {
                time += dt
                    .get(member_index - 1)
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
            }
            let text = member.as_str().unwrap_or_default();
            let chunk = match record_type {
                "text-chunks" => json!({ "type": "text-delta", "index": index, "text": text }),
                "reasoning-chunks" => {
                    json!({ "type": "reasoning-delta", "index": index, "text": text })
                }
                "tool-call-chunks" => {
                    let mut value = json!({
                        "type": "tool-call-delta",
                        "index": index,
                        "id": record.get("id").cloned().unwrap_or(Value::Null),
                        "argumentsDelta": text,
                    });
                    if let Some(name) = record.get("name").cloned() {
                        value
                            .as_object_mut()
                            .expect("object")
                            .insert("name".to_owned(), name);
                    }
                    value
                }
                _ => continue,
            };
            chunks.push(TimedChunk { time, chunk });
        }
    }
    chunks
}
