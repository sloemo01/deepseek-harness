//! One-shot cold session read through the handle-based persistence seam.

use async_trait::async_trait;
use serde_json::{Value, json};

use super::config::CancellationToken;
use super::types::{SessionEvent, SessionHeader, SessionId, SessionLogOffset, SurfaceOp};

/// A stored session log balanced for read-only viewing.
#[derive(Clone, Debug, PartialEq)]
pub struct ColdSessionLog {
    pub event_state: String,
    pub header: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub persisted_event_count: SessionLogOffset,
    pub events: Vec<SessionEvent>,
}

/// Read result returned by a persistence handle.
pub struct SessionHandleReadResult {
    pub event_state: String,
    pub events: Vec<SessionEvent>,
}

/// Narrow cold-read handle seam owned by session-persistence.
#[async_trait]
pub trait SessionReadHandle: Send {
    fn header(&self) -> &SessionHeader;
    fn inherited_event_count(&self) -> SessionLogOffset;
    async fn read(
        &self,
        start: SessionLogOffset,
        signal: Option<&CancellationToken>,
    ) -> Result<SessionHandleReadResult, String>;
    async fn close(self: Box<Self>) -> Result<(), String>;
}

/// Narrow persistence seam needed by cold reads.
#[async_trait]
pub trait SessionColdPersistence: Send + Sync {
    async fn open_read(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> Result<Box<dyn SessionReadHandle>, String>;
}

fn event_text_value(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or_default()
}

/// Deterministic synthetic events that close an open tail turn. Unmatched calls
/// receive error results first, followed by open step/turn boundaries; sequences
/// continue the log and timestamps reuse the last real event.
pub fn interrupted_turn_closers(events: &[SessionEvent]) -> Vec<SessionEvent> {
    let mut open_turn: Option<i64> = None;
    let mut open_step: Option<i64> = None;
    let mut pending = Vec::<(String, i64, i64, Option<i64>)>::new();
    for event in events {
        match event.event_type.as_str() {
            "turn/start" => {
                open_turn = event.data.get("turn").and_then(Value::as_i64);
                open_step = None;
                pending.clear();
            }
            "turn/end" => {
                open_turn = None;
                open_step = None;
                pending.clear();
            }
            "step/start" => open_step = event.data.get("step").and_then(Value::as_i64),
            "step/end" => {
                open_step = None;
                pending.clear();
            }
            "assistant/message" => {
                let turn = event
                    .data
                    .get("turn")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let step = event
                    .data
                    .get("step")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                if let Some(content) = event
                    .data
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    for block in content {
                        if block.get("type").and_then(Value::as_str) == Some("tool-call") {
                            if let Some(id) = block.get("id").and_then(Value::as_str) {
                                pending.push((id.to_owned(), turn, step, None));
                            }
                        }
                    }
                }
            }
            "tool/call" => {
                if let Some(call_id) = event.data.get("callId").and_then(Value::as_str) {
                    if let Some(entry) = pending.iter_mut().find(|entry| entry.0 == call_id) {
                        entry.3 = Some(event.seq);
                    }
                }
            }
            "tool/result" => {
                let call_id = event
                    .data
                    .get("message")
                    .and_then(|m| m.get("source"))
                    .and_then(|s| s.get("callId"))
                    .and_then(Value::as_str)
                    .or_else(|| event.data.get("callId").and_then(Value::as_str));
                if let Some(call_id) = call_id {
                    let turn = event.data.get("turn").and_then(Value::as_i64);
                    let step = event.data.get("step").and_then(Value::as_i64);
                    if matches!(event.surface_op, Some(SurfaceOp::Append(ref op)) if op == "append")
                    {
                        pending.retain(|entry| {
                            entry.0 != call_id || Some(entry.1) != turn || Some(entry.2) != step
                        });
                    }
                }
            }
            _ => {}
        }
    }
    let (Some(turn), Some(last)) = (open_turn, events.last()) else {
        return Vec::new();
    };
    let mut seq = last.seq + 1;
    let time = last.time;
    let mut closers = Vec::new();
    for (call_id, call_turn, step, call_seq) in pending {
        let started = call_seq.is_some();
        let text = if started {
            "The tool call was interrupted after it was recorded, but no result was durably recorded. Its outcome is unknown. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly."
        } else {
            "The tool call was interrupted before the Harness recorded it as started. Retry it if it is still needed."
        };
        let data = json!({
            "turn": call_turn,
            "step": step,
            "message": {
                "id": format!("interrupted-tool-result-{call_id}-{seq}"),
                "role": "tool",
                "toolCallId": call_id,
                "isError": true,
                "source": {"kind":"tool","callId":call_id},
                "content": [{"type":"text","text":text}],
            },
            "error": started.then_some(json!({"name":"ToolOutcomeUnknownError","code":"TOOL_OUTCOME_UNKNOWN"}))
                .unwrap_or_else(|| json!({"name":"ToolNotStartedError","code":"TOOL_NOT_STARTED"})),
        });
        let mut source_event_seqs = Vec::new();
        if let Some(call_seq) = call_seq {
            source_event_seqs.push(call_seq);
        }
        if data.get("error").is_some() {}
        closers.push(SessionEvent {
            event_type: "tool/result".into(),
            seq,
            time,
            data: data.clone(),
            surface_op: Some(SurfaceOp::Append("append".into())),
            source_event_seqs,
            extra: Default::default(),
        });
        seq += 1;
    }
    if let Some(step) = open_step {
        closers.push(SessionEvent {
            event_type: "step/end".into(),
            seq,
            time,
            data: json!({"turn":turn,"step":step}),
            surface_op: None,
            source_event_seqs: vec![],
            extra: Default::default(),
        });
        seq += 1;
    }
    closers.push(SessionEvent {
        event_type: "turn/end".into(),
        seq,
        time,
        data: json!({"turn":turn,"reason":{"kind":"interrupted"}}),
        surface_op: None,
        source_event_seqs: vec![],
        extra: Default::default(),
    });
    let _ = event_text_value;
    closers
}

/// Read one complete stored session log without retaining write ownership.
pub async fn read_cold_session_log(
    persistence: &dyn SessionColdPersistence,
    session_id: &SessionId,
    signal: Option<&CancellationToken>,
) -> Result<ColdSessionLog, String> {
    let handle = persistence.open_read(session_id, signal).await?;
    let read = match handle.read(0, signal).await {
        Ok(read) => read,
        Err(error) => {
            let _ = handle.close().await;
            return Err(error);
        }
    };
    let header = handle.header().clone();
    let inherited_event_count = handle.inherited_event_count();
    handle.close().await?;
    let persisted_count = read.events.len() as SessionLogOffset;
    let mut events = read.events;
    events.extend(interrupted_turn_closers(&events));
    Ok(ColdSessionLog {
        event_state: read.event_state,
        header,
        inherited_event_count,
        persisted_event_count: persisted_count,
        events,
    })
}
