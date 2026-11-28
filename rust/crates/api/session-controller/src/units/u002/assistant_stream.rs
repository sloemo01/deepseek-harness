//! Process-local assistant stream compaction, reconnect baselines, and the
//! Client presentation fold that joins transient frames to durable settlements.

use crate::units::u002::event_window::{
    AssistantLiveChunkEvent, SessionAssistantSettlementEntry, SessionEventLikeEntry,
    SessionLiveEventEntry, SessionTransientEventEntry,
};
use crate::units::u002::wire::{
    LlmAttemptId, SessionAssistantStreamAttempt, SessionAssistantStreamBaseline,
    SessionAssistantStreamFrame, SessionAssistantStreamOutcome, SessionWireEvent,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// One model chunk paired with its original Session timestamp.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct TimedStreamChunk {
    pub time: i64,
    pub chunk: Value,
}

fn chunk_type(chunk: &Value) -> Option<&str> {
    chunk.get("type").and_then(Value::as_str)
}

fn chunk_string<'a>(chunk: &'a Value, key: &str) -> Option<&'a str> {
    chunk.get(key).and_then(Value::as_str)
}

fn chunk_i64(chunk: &Value, key: &str) -> Option<i64> {
    chunk.get(key).and_then(Value::as_i64)
}

fn safe_gap(previous: i64, next: i64) -> Option<i64> {
    let gap = next.checked_sub(previous)?;
    if previous.checked_add(gap) == Some(next) {
        Some(gap)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
enum MutableRecord {
    TextChunks {
        time0: i64,
        index: i64,
        dt: Vec<i64>,
        texts: Vec<String>,
        last_time: i64,
        reasoning: bool,
    },
    ToolCallChunks {
        time0: i64,
        index: i64,
        dt: Vec<i64>,
        id: String,
        name: Option<String>,
        args: Vec<String>,
        last_time: i64,
    },
    Chunk {
        time: i64,
        chunk: Value,
    },
}

impl MutableRecord {
    fn snapshot(&self) -> Value {
        match self {
            Self::TextChunks {
                time0,
                index,
                dt,
                texts,
                reasoning,
                ..
            } => json!({
                "type": if *reasoning { "reasoning-chunks" } else { "text-chunks" },
                "time0": time0,
                "index": index,
                "dt": dt,
                "texts": texts,
            }),
            Self::ToolCallChunks {
                time0,
                index,
                dt,
                id,
                name,
                args,
                ..
            } => {
                let mut object = Map::new();
                object.insert("type".to_owned(), json!("tool-call-chunks"));
                object.insert("time0".to_owned(), json!(time0));
                object.insert("index".to_owned(), json!(index));
                object.insert("dt".to_owned(), json!(dt));
                object.insert("id".to_owned(), json!(id));
                if let Some(name) = name {
                    object.insert("name".to_owned(), json!(name));
                }
                object.insert("args".to_owned(), json!(args));
                Value::Object(object)
            }
            Self::Chunk { time, chunk } => json!({ "type": "chunk", "time": time, "chunk": chunk }),
        }
    }
}

/// Incrementally compacts one assistant attempt without retaining a second
/// raw-chunk list. The packing layout is the durable LLM `AssistantStreamRecord`
/// format used by the TypeScript implementation.
#[derive(Debug, Clone, Default)]
pub struct AssistantStreamAccumulator {
    records: Vec<MutableRecord>,
}

impl AssistantStreamAccumulator {
    /// Add one timed chunk and return the detached value that was accepted.
    pub fn push(&mut self, value: TimedStreamChunk) -> Result<TimedStreamChunk, String> {
        if value.time < -9_007_199_254_740_991 || value.time > 9_007_199_254_740_991 {
            return Err(format!(
                "Assistant stream time must be a safe integer, got {}",
                value.time
            ));
        }
        if !value.chunk.is_object() {
            return Err("Assistant stream chunk must be losslessly JSON-serializable".to_owned());
        }
        let time = value.time;
        let chunk = value.chunk.clone();
        match chunk_type(&chunk) {
            Some(kind @ ("text-delta" | "reasoning-delta")) => {
                let index = chunk_i64(&chunk, "index")
                    .filter(|index| *index >= 0)
                    .ok_or_else(|| format!("{kind} index must be a non-negative safe integer"))?;
                let text = chunk_string(&chunk, "text")
                    .ok_or_else(|| format!("{kind} text must be a string"))?
                    .to_owned();
                let reasoning = kind == "reasoning-delta";
                let mut appended = false;
                if let Some(MutableRecord::TextChunks {
                    index: previous_index,
                    dt,
                    texts,
                    last_time,
                    reasoning: previous_reasoning,
                    ..
                }) = self.records.last_mut()
                {
                    if *previous_reasoning == reasoning && *previous_index == index {
                        if let Some(gap) = safe_gap(*last_time, time) {
                            dt.push(gap);
                            texts.push(text.clone());
                            *last_time = time;
                            appended = true;
                        }
                    }
                }
                if !appended {
                    self.records.push(MutableRecord::TextChunks {
                        time0: time,
                        index,
                        dt: Vec::new(),
                        texts: vec![text],
                        last_time: time,
                        reasoning,
                    });
                }
            }
            Some("tool-call-delta") => {
                let index = chunk_i64(&chunk, "index")
                    .filter(|index| *index >= 0)
                    .ok_or_else(|| {
                        "tool-call-delta index must be a non-negative safe integer".to_owned()
                    })?;
                let id = chunk_string(&chunk, "id")
                    .ok_or_else(|| "tool-call-delta id must be a string".to_owned())?
                    .to_owned();
                let has_name = chunk
                    .as_object()
                    .is_some_and(|object| object.contains_key("name"));
                let name = if has_name {
                    Some(
                        chunk_string(&chunk, "name")
                            .ok_or_else(|| "tool-call-delta name must be a string".to_owned())?
                            .to_owned(),
                    )
                } else {
                    None
                };
                let arguments_delta = chunk_string(&chunk, "argumentsDelta")
                    .ok_or_else(|| "tool-call-delta argumentsDelta must be a string".to_owned())?
                    .to_owned();
                if id.is_empty() || name.as_deref() == Some("") {
                    self.records.push(MutableRecord::Chunk {
                        time,
                        chunk: chunk.clone(),
                    });
                    return Ok(value);
                }
                let mut appended = false;
                if let Some(MutableRecord::ToolCallChunks {
                    index: previous_index,
                    dt,
                    id: previous_id,
                    name: previous_name,
                    args,
                    last_time,
                    ..
                }) = self.records.last_mut()
                {
                    if *previous_index == index
                        && *previous_id == id
                        && *previous_name == name
                        && safe_gap(*last_time, time).is_some()
                    {
                        dt.push(safe_gap(*last_time, time).expect("gap checked"));
                        args.push(arguments_delta.clone());
                        *last_time = time;
                        appended = true;
                    }
                }
                if !appended {
                    self.records.push(MutableRecord::ToolCallChunks {
                        time0: time,
                        index,
                        dt: Vec::new(),
                        id,
                        name,
                        args: vec![arguments_delta],
                        last_time: time,
                    });
                }
            }
            Some("block-start" | "block-end" | "usage" | "finish") => {
                self.records.push(MutableRecord::Chunk {
                    time,
                    chunk: chunk.clone(),
                });
            }
            Some(other) => {
                return Err(format!(
                    "unreachable variant in AssistantStreamAccumulator.push: {other}"
                ));
            }
            None => return Err("Assistant stream chunk type must be a string".to_owned()),
        }
        Ok(value)
    }

    /// Return the current compact immutable record list.
    pub fn snapshot(&self) -> Vec<Value> {
        self.records.iter().map(MutableRecord::snapshot).collect()
    }
}

fn validate_run(record: &Value, members: usize, label: &str) -> Result<(), String> {
    let time0 = record
        .get("time0")
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("{label} time0 must be a safe integer"))?;
    let index = record
        .get("index")
        .and_then(Value::as_i64)
        .filter(|index| *index >= 0)
        .ok_or_else(|| format!("{label} index must be a non-negative safe integer"))?;
    let dt = record
        .get("dt")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{label} dt must be an array"))?;
    if index < 0 || dt.len() + 1 != members {
        return Err(format!(
            "{label} dt must contain one fewer entry than its members"
        ));
    }
    let mut time = time0;
    for gap in dt {
        let gap = gap
            .as_i64()
            .ok_or_else(|| format!("{label} dt entries must be safe integers"))?;
        time = time
            .checked_add(gap)
            .ok_or_else(|| format!("{label} reconstructed time must be a safe integer"))?;
    }
    Ok(())
}

/// Expand compact records into the exact timed chunk sequence.
pub fn expand_assistant_stream(stream: &[Value]) -> Result<Vec<TimedStreamChunk>, String> {
    let mut chunks = Vec::new();
    for record in stream {
        let record_type = record
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "Assistant stream record type must be a string".to_owned())?;
        match record_type {
            "chunk" => {
                let time = record
                    .get("time")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| "chunk time must be a safe integer".to_owned())?;
                let chunk = record
                    .get("chunk")
                    .cloned()
                    .filter(Value::is_object)
                    .ok_or_else(|| {
                        "Assistant stream raw chunk must be a lossless JSON object".to_owned()
                    })?;
                chunks.push(TimedStreamChunk { time, chunk });
            }
            kind @ ("text-chunks" | "reasoning-chunks" | "tool-call-chunks") => {
                let member_key = if kind == "tool-call-chunks" {
                    "args"
                } else {
                    "texts"
                };
                let members = record
                    .get(member_key)
                    .and_then(Value::as_array)
                    .ok_or_else(|| format!("{kind} {member_key} must be an array"))?;
                if members.is_empty() {
                    return Err(format!("{kind} {member_key} must be non-empty"));
                }
                validate_run(record, members.len(), kind)?;
                let time0 = record
                    .get("time0")
                    .and_then(Value::as_i64)
                    .expect("validated");
                let index = record
                    .get("index")
                    .and_then(Value::as_i64)
                    .expect("validated");
                let dt = record
                    .get("dt")
                    .and_then(Value::as_array)
                    .expect("validated");
                let mut time = time0;
                for (member_index, member) in members.iter().enumerate() {
                    if member_index > 0 {
                        time += dt[member_index - 1].as_i64().expect("validated");
                    }
                    let text = member
                        .as_str()
                        .ok_or_else(|| format!("{kind} {member_key} entries must be strings"))?;
                    let chunk = match kind {
                        "text-chunks" => {
                            json!({ "type": "text-delta", "index": index, "text": text })
                        }
                        "reasoning-chunks" => {
                            json!({ "type": "reasoning-delta", "index": index, "text": text })
                        }
                        _ => {
                            let id = record
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|id| !id.is_empty())
                                .ok_or_else(|| {
                                    "tool-call-chunks id must be a non-empty string".to_owned()
                                })?;
                            let mut object = Map::new();
                            object.insert("type".to_owned(), json!("tool-call-delta"));
                            object.insert("index".to_owned(), json!(index));
                            object.insert("id".to_owned(), json!(id));
                            if let Some(name) = record.get("name") {
                                let name = name
                                    .as_str()
                                    .filter(|name| !name.is_empty())
                                    .ok_or_else(|| {
                                        "tool-call-chunks name must be a non-empty string"
                                            .to_owned()
                                    })?;
                                object.insert("name".to_owned(), json!(name));
                            }
                            object.insert("argumentsDelta".to_owned(), json!(text));
                            Value::Object(object)
                        }
                    };
                    chunks.push(TimedStreamChunk { time, chunk });
                }
            }
            other => return Err(format!("Assistant stream record has unknown type {other}")),
        }
    }
    Ok(chunks)
}

#[derive(Debug, Clone)]
struct MutableAttempt {
    attempt_id: LlmAttemptId,
    started_after_seq: i64,
    turn: i64,
    step: i64,
    stream: AssistantStreamAccumulator,
    next_index: usize,
}

/// Folds dense Host frames and materializes one immutable reconnect baseline
/// per accepted revision.
#[derive(Default)]
pub struct SessionAssistantStreamAccumulator {
    active_attempt: Option<MutableAttempt>,
    revision: u64,
    snapshot_value: SessionAssistantStreamBaseline,
    dirty: bool,
}

impl SessionAssistantStreamAccumulator {
    /// Fold one trusted frame from the current attached Agent lifecycle.
    pub fn accept(&mut self, frame: &SessionAssistantStreamFrame, durable_cursor: i64) {
        let frame_revision = match frame {
            SessionAssistantStreamFrame::Start { revision, .. }
            | SessionAssistantStreamFrame::Chunk { revision, .. }
            | SessionAssistantStreamFrame::End { revision, .. } => *revision,
        };
        if matches!(
            frame,
            SessionAssistantStreamFrame::Start { revision: 1, .. }
        ) && self.revision != 0
        {
            self.active_attempt = None;
            self.revision = 0;
        }
        if frame_revision != self.revision + 1 {
            self.active_attempt = None;
            self.revision = frame_revision;
            self.dirty = true;
            return;
        }
        self.revision = frame_revision;
        match frame {
            SessionAssistantStreamFrame::Start {
                attempt_id,
                turn,
                step,
                ..
            } => {
                self.active_attempt = Some(MutableAttempt {
                    attempt_id: attempt_id.clone(),
                    started_after_seq: durable_cursor,
                    turn: *turn,
                    step: *step,
                    stream: AssistantStreamAccumulator::default(),
                    next_index: 0,
                });
            }
            SessionAssistantStreamFrame::Chunk {
                attempt_id,
                index,
                time,
                chunk,
                ..
            } => {
                let valid = self.active_attempt.as_ref().is_some_and(|attempt| {
                    attempt.attempt_id == *attempt_id && attempt.next_index == *index
                });
                if !valid {
                    self.active_attempt = None;
                } else if let Some(attempt) = self.active_attempt.as_mut() {
                    let _ = attempt.stream.push(TimedStreamChunk {
                        time: *time,
                        chunk: chunk.clone(),
                    });
                    attempt.next_index += 1;
                }
            }
            SessionAssistantStreamFrame::End { .. } => {
                self.active_attempt = None;
            }
        }
        self.dirty = true;
    }

    /// Read the cached reconnect baseline.
    pub fn snapshot(&mut self) -> SessionAssistantStreamBaseline {
        if !self.dirty {
            return self.snapshot_value.clone();
        }
        self.snapshot_value = SessionAssistantStreamBaseline {
            revision: self.revision,
            active_attempt: self.active_attempt.as_ref().map(|attempt| {
                SessionAssistantStreamAttempt {
                    attempt_id: attempt.attempt_id.clone(),
                    started_after_seq: attempt.started_after_seq,
                    turn: attempt.turn,
                    step: attempt.step,
                    next_index: attempt.next_index,
                    stream: attempt.stream.snapshot(),
                }
            }),
        };
        self.dirty = false;
        self.snapshot_value.clone()
    }
}

#[derive(Debug, Clone)]
struct ActiveAttempt {
    attempt_id: LlmAttemptId,
    started_after_seq: i64,
    turn: i64,
    step: i64,
    next_index: usize,
}

/// One Web publication decision from the assistant stream fold.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientAssistantStreamResult {
    Publish {
        entry: SessionLiveEventEntry,
        retire_attempt_id: Option<LlmAttemptId>,
    },
    Settlement {
        attempt_id: LlmAttemptId,
        entry: Box<SessionAssistantSettlementEntry>,
    },
    Abandonment {
        attempt_id: LlmAttemptId,
    },
    Transient {
        entry: Box<SessionTransientEventEntry>,
    },
    Rebaseline,
}

/// Keeps transient Assistant presentation behind one settlement-aware interface.
#[derive(Default)]
pub struct ClientAssistantStream {
    active_attempt: Option<ActiveAttempt>,
    retained_attempt: Option<(LlmAttemptId, i64, i64)>,
    pending: HashMap<i64, SessionAssistantSettlementEntry>,
    published_seqs: HashSet<i64>,
    durable_cursor: i64,
    transient_in_gap: usize,
}

impl ClientAssistantStream {
    /// Create an empty fold at durable cursor -1.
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
    ) -> Result<Vec<SessionEventLikeEntry>, String> {
        self.pending.clear();
        self.transient_in_gap = 0;
        self.active_attempt = None;
        self.retained_attempt = None;
        let opening = baseline.and_then(|baseline| baseline.active_attempt.as_ref());
        if let Some(opening) = opening {
            self.active_attempt = Some(ActiveAttempt {
                attempt_id: opening.attempt_id.clone(),
                started_after_seq: opening.started_after_seq,
                turn: opening.turn,
                step: opening.step,
                next_index: opening.next_index,
            });
        }
        let mut visible = entries.to_vec();
        self.published_seqs = visible
            .iter()
            .filter_map(|entry| entry.durable().map(|event| event.seq))
            .collect();
        self.durable_cursor = visible
            .iter()
            .map(SessionEventLikeEntry::seq)
            .fold(-1.0, f64::max) as i64;
        if let Some(opening) = opening {
            for (index, member) in expand_assistant_stream(&opening.stream)?.iter().enumerate() {
                self.transient_in_gap += 1;
                visible.push(SessionEventLikeEntry::Transient {
                    event: AssistantLiveChunkEvent::new(
                        self.durable_cursor as f64 + 1.0
                            - 1.0 / (self.transient_in_gap as f64 + 1.0),
                        member.time,
                        opening.attempt_id.clone(),
                        opening.turn,
                        opening.step,
                        member.chunk.clone(),
                    ),
                });
                if index + 1 >= opening.next_index {
                    break;
                }
            }
        }
        Ok(visible)
    }

    /// Stage one durable v2 settlement while its matching live attempt is open.
    pub fn accept_durable(
        &mut self,
        entry: SessionLiveEventEntry,
    ) -> Option<ClientAssistantStreamResult> {
        let event = entry.durable()?.clone();
        self.durable_cursor = self.durable_cursor.max(event.seq);
        self.transient_in_gap = 0;
        if is_assistant_settlement(&event) && self.attempt_for_settlement(&event).is_some() {
            if self.pending.contains_key(&event.seq) {
                return Some(ClientAssistantStreamResult::Rebaseline);
            }
            self.pending.insert(event.seq, entry);
            return None;
        }
        Some(self.publish(entry))
    }

    /// Fold one dense transient frame and release its named durable settlement.
    pub fn accept_frame(
        &mut self,
        frame: &SessionAssistantStreamFrame,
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
                    attempt_id: attempt_id.clone(),
                    started_after_seq: *started_after_seq,
                    turn: *turn,
                    step: *step,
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
                if attempt.attempt_id != *attempt_id {
                    return None;
                }
                if *index != attempt.next_index {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                }
                attempt.next_index += 1;
                self.transient_in_gap += 1;
                Some(ClientAssistantStreamResult::Transient {
                    entry: Box::new(SessionEventLikeEntry::Transient {
                        event: AssistantLiveChunkEvent::new(
                            self.durable_cursor as f64 + 1.0
                                - 1.0 / (self.transient_in_gap as f64 + 1.0),
                            *time,
                            attempt_id.clone(),
                            attempt.turn,
                            attempt.step,
                            chunk.clone(),
                        ),
                    }),
                })
            }
            SessionAssistantStreamFrame::End {
                attempt_id,
                index,
                outcome,
                ..
            } => {
                let attempt = self.active_attempt.as_ref()?.clone();
                if attempt.attempt_id != *attempt_id {
                    return None;
                }
                self.active_attempt = None;
                if *index != attempt.next_index {
                    return Some(ClientAssistantStreamResult::Rebaseline);
                }
                match outcome {
                    SessionAssistantStreamOutcome::Abandoned => {
                        if self.pending.is_empty() {
                            Some(ClientAssistantStreamResult::Abandonment {
                                attempt_id: attempt.attempt_id,
                            })
                        } else {
                            Some(ClientAssistantStreamResult::Rebaseline)
                        }
                    }
                    SessionAssistantStreamOutcome::Committed { event_type, seq } => {
                        if self.published_seqs.contains(seq) {
                            return None;
                        }
                        let entry = self.pending.get(seq).cloned();
                        let Some(entry) = entry else {
                            return Some(ClientAssistantStreamResult::Rebaseline);
                        };
                        let event = entry.durable()?;
                        if event.event_type != *event_type {
                            return Some(ClientAssistantStreamResult::Rebaseline);
                        }
                        self.pending.remove(seq);
                        if event.event_type == "assistant/message"
                            && event.data.get("interrupted").and_then(Value::as_bool) != Some(true)
                        {
                            self.retained_attempt =
                                Some((attempt.attempt_id.clone(), attempt.turn, attempt.step));
                            return Some(self.publish(entry));
                        }
                        self.published_seqs.insert(event.seq);
                        Some(ClientAssistantStreamResult::Settlement {
                            attempt_id: attempt.attempt_id,
                            entry: Box::new(entry),
                        })
                    }
                }
            }
        }
    }

    fn attempt_for_settlement(&self, event: &SessionWireEvent) -> Option<&ActiveAttempt> {
        let attempt = self.active_attempt.as_ref()?;
        if event.event_type == "assistant/message" && !event.is_append_surface_event() {
            return None;
        }
        if event.seq <= attempt.started_after_seq {
            return None;
        }
        let turn = event.data.get("turn").and_then(Value::as_i64)?;
        let step = event.data.get("step").and_then(Value::as_i64)?;
        if turn != attempt.turn || step != attempt.step {
            return None;
        }
        Some(attempt)
    }

    fn publish(&mut self, entry: SessionLiveEventEntry) -> ClientAssistantStreamResult {
        if let Some(event) = entry.durable() {
            self.published_seqs.insert(event.seq);
            if let Some((attempt_id, turn, step)) = self.retained_attempt.clone() {
                if event.event_type == "step/end"
                    && event.data.get("turn").and_then(Value::as_i64) == Some(turn)
                    && event.data.get("step").and_then(Value::as_i64) == Some(step)
                {
                    self.retained_attempt = None;
                    return ClientAssistantStreamResult::Publish {
                        entry,
                        retire_attempt_id: Some(attempt_id),
                    };
                }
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
