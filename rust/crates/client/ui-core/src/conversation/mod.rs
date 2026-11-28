//! Neutral transcript event folding and row projection.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    #[serde(default)]
    pub agent_available: bool,
    pub session_id: String,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub blank: bool,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub projections: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWireEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: i64,
    pub time: i64,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub ignorable: Option<bool>,
}

impl Default for SessionWireEvent {
    fn default() -> Self {
        Self {
            event_type: String::new(),
            seq: 0,
            time: 0,
            data: Value::Null,
            ignorable: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEventEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    pub event: SessionWireEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionFollowFrame {
    Snapshot {
        cursor: i64,
        records: Vec<SessionEventEntry>,
        #[serde(rename = "hasMore")]
        has_more: bool,
        #[serde(default)]
        projections: Value,
        #[serde(default, rename = "assistantStream")]
        assistant_stream: Option<Value>,
    },
    Event {
        event: SessionWireEvent,
    },
    AssistantStream {
        frame: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptRowKind {
    User,
    Assistant,
    Reasoning,
    Process,
    Notice,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptRow {
    pub key: String,
    pub kind: TranscriptRowKind,
    pub text: String,
    pub detail: Option<String>,
    pub seq: Option<i64>,
    pub streaming: bool,
}

impl TranscriptRow {
    fn durable(kind: TranscriptRowKind, seq: i64, ordinal: usize, text: String) -> Self {
        Self {
            key: format!("seq:{seq}:{ordinal}"),
            kind,
            text,
            detail: None,
            seq: Some(seq),
            streaming: false,
        }
    }
}

/// Reconnect-safe transcript projection. A snapshot replaces durable state;
/// event sequence numbers are never appended twice. Cursorless assistant stream
/// rows are transient and vanish when their attempt commits or is abandoned.
#[derive(Clone, Debug, Default)]
pub struct TranscriptProjection {
    pub rows: Vec<TranscriptRow>,
    seen_sequences: HashSet<i64>,
    live_row_key: Option<String>,
    live_text: String,
}

impl TranscriptProjection {
    pub fn apply_frame(&mut self, frame: SessionFollowFrame) {
        match frame {
            SessionFollowFrame::Snapshot {
                records,
                assistant_stream,
                ..
            } => {
                self.rows.clear();
                self.seen_sequences.clear();
                self.live_row_key = None;
                self.live_text.clear();
                for record in records {
                    self.append_event(&record.event);
                }
                if let Some(stream) = assistant_stream {
                    self.apply_assistant_baseline(&stream);
                }
            }
            SessionFollowFrame::Event { event } => self.append_event(&event),
            SessionFollowFrame::AssistantStream { frame } => self.apply_assistant_frame(&frame),
        }
    }

    pub fn append_event(&mut self, event: &SessionWireEvent) {
        if event.seq >= 0 && !self.seen_sequences.insert(event.seq) {
            return;
        }
        if self.live_committed_by(event) {
            self.live_row_key = None;
            self.live_text.clear();
        }
        let rows = project_event(event);
        self.append_projected_rows(rows);
    }

    /// Fold contiguous process rows into one activity group. Individual tool
    /// events remain independently keyed in the durable log; grouping is only
    /// a view concern and therefore does not disturb replay identity.
    fn append_projected_rows(&mut self, rows: Vec<TranscriptRow>) {
        for row in rows {
            if row.kind == TranscriptRowKind::Process
                && let Some(last) = self.rows.last_mut()
                && last.kind == TranscriptRowKind::Process
                && !last.streaming
            {
                last.text.push('\n');
                last.text.push_str(&row.text);
                let count = last
                    .detail
                    .as_deref()
                    .and_then(|detail| detail.strip_suffix(" steps"))
                    .and_then(|count| count.parse::<usize>().ok())
                    .unwrap_or(1)
                    + 1;
                last.detail = Some(format!("{count} steps"));
                continue;
            }
            self.rows.push(row);
        }
    }

    fn live_committed_by(&self, event: &SessionWireEvent) -> bool {
        self.live_row_key.is_some()
            && matches!(
                event.event_type.as_str(),
                "assistant/message" | "assistant/attempt"
            )
    }

    fn apply_assistant_baseline(&mut self, baseline: &Value) {
        let Some(active) = baseline.get("activeAttempt") else {
            return;
        };
        let attempt_id = active
            .get("attemptId")
            .and_then(Value::as_str)
            .unwrap_or("live");
        let mut text = String::new();
        if let Some(items) = active.get("stream").and_then(Value::as_array) {
            for item in items {
                append_chunk_text(item.get("chunk").unwrap_or(item), &mut text);
            }
        }
        self.publish_live(attempt_id, text, true);
    }

    fn apply_assistant_frame(&mut self, frame: &Value) {
        match frame.get("type").and_then(Value::as_str) {
            Some("start") => {
                let id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .unwrap_or("live");
                self.publish_live(id, String::new(), true);
            }
            Some("chunk") => {
                let id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .unwrap_or("live");
                if self.live_row_key.as_deref() != Some(live_key(id).as_str()) {
                    self.publish_live(id, String::new(), true);
                }
                append_chunk_text(
                    frame.get("chunk").unwrap_or(&Value::Null),
                    &mut self.live_text,
                );
                self.publish_live(id, self.live_text.clone(), true);
            }
            Some("end") => {
                let id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .unwrap_or("live");
                let key = live_key(id);
                self.rows.retain(|row| row.key != key);
                if self.live_row_key.as_deref() == Some(key.as_str()) {
                    self.live_row_key = None;
                    self.live_text.clear();
                }
            }
            _ => {}
        }
    }

    fn publish_live(&mut self, attempt_id: &str, text: String, streaming: bool) {
        let key = live_key(attempt_id);
        self.live_row_key = Some(key.clone());
        self.live_text = text.clone();
        let row = TranscriptRow {
            key: key.clone(),
            kind: TranscriptRowKind::Assistant,
            text,
            detail: Some("Streaming".into()),
            seq: None,
            streaming,
        };
        if let Some(existing) = self.rows.iter_mut().find(|row| row.key == key) {
            *existing = row;
        } else {
            self.rows.push(row);
        }
    }
}

fn live_key(attempt_id: &str) -> String {
    format!("live:{attempt_id}")
}

fn append_chunk_text(chunk: &Value, output: &mut String) {
    match chunk.get("type").and_then(Value::as_str) {
        Some("text-delta") | Some("reasoning-delta") => {
            if let Some(text) = chunk.get("text").and_then(Value::as_str) {
                output.push_str(text);
            }
        }
        Some("block-end") => {
            if let Some(text) = chunk.pointer("/block/text").and_then(Value::as_str) {
                output.push_str(text);
            }
        }
        _ => {
            if let Some(text) = chunk.get("text").and_then(Value::as_str) {
                output.push_str(text);
            }
        }
    }
}

/// Project one durable event to display rows. Content stays text-only here;
/// adapters must never interpolate raw HTML.
pub fn project_event(event: &SessionWireEvent) -> Vec<TranscriptRow> {
    let data = &event.data;
    match event.event_type.as_str() {
        "user/message" => {
            if data.pointer("/source/kind").and_then(Value::as_str) != Some("user") {
                return Vec::new();
            }
            content_text(data.get("content"))
                .map(|text| {
                    vec![TranscriptRow::durable(
                        TranscriptRowKind::User,
                        event.seq,
                        0,
                        text,
                    )]
                })
                .unwrap_or_default()
        }
        "assistant/message" => project_assistant_message(event),
        "tool/call" => {
            let name = data.get("name").and_then(Value::as_str).unwrap_or("tool");
            vec![TranscriptRow::durable(
                TranscriptRowKind::Process,
                event.seq,
                0,
                format!("Running {name}"),
            )]
        }
        "tool/result" => {
            let is_error = data
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let text = content_text(data.get("content")).unwrap_or_else(|| "Tool completed".into());
            vec![TranscriptRow::durable(
                if is_error {
                    TranscriptRowKind::Error
                } else {
                    TranscriptRowKind::Process
                },
                event.seq,
                0,
                truncate(&text, 400),
            )]
        }
        kind if kind.starts_with("tool/") => {
            let label = kind.strip_prefix("tool/").unwrap_or(kind).replace('-', " ");
            vec![TranscriptRow::durable(
                TranscriptRowKind::Process,
                event.seq,
                0,
                label,
            )]
        }
        "turn/start" => vec![TranscriptRow::durable(
            TranscriptRowKind::Notice,
            event.seq,
            0,
            "Turn started".into(),
        )],
        "turn/end" => vec![TranscriptRow::durable(
            TranscriptRowKind::Notice,
            event.seq,
            0,
            "Turn finished".into(),
        )],
        "command/run" => vec![TranscriptRow::durable(
            TranscriptRowKind::Process,
            event.seq,
            0,
            format!(
                "Running command /{}",
                data.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("command")
            ),
        )],
        "command/done" => vec![TranscriptRow::durable(
            if data.get("kind").and_then(Value::as_str) == Some("error") {
                TranscriptRowKind::Error
            } else {
                TranscriptRowKind::Process
            },
            event.seq,
            0,
            data.get("text")
                .and_then(Value::as_str)
                .unwrap_or("Command finished")
                .into(),
        )],
        "session/error" | "agent/error" => vec![TranscriptRow::durable(
            TranscriptRowKind::Error,
            event.seq,
            0,
            data.get("message")
                .and_then(Value::as_str)
                .unwrap_or("Agent error")
                .into(),
        )],
        _ => Vec::new(),
    }
}

fn project_assistant_message(event: &SessionWireEvent) -> Vec<TranscriptRow> {
    let mut rows = Vec::new();
    let blocks = event
        .data
        .pointer("/message/content")
        .and_then(Value::as_array);
    let Some(blocks) = blocks else { return rows };
    for (ordinal, block) in blocks.iter().enumerate() {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => rows.push(TranscriptRow::durable(
                TranscriptRowKind::Assistant,
                event.seq,
                ordinal,
                block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
            )),
            Some("reasoning") => rows.push(TranscriptRow::durable(
                TranscriptRowKind::Reasoning,
                event.seq,
                ordinal,
                block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
            )),
            Some("tool-call") => rows.push(TranscriptRow::durable(
                TranscriptRowKind::Process,
                event.seq,
                ordinal,
                format!(
                    "Calling {}",
                    block.get("name").and_then(Value::as_str).unwrap_or("tool")
                ),
            )),
            _ => {}
        }
    }
    rows
}

fn content_text(content: Option<&Value>) -> Option<String> {
    let items = content?.as_array()?;
    let mut text = String::new();
    let mut files = 0usize;
    for item in items {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(item.get("text").and_then(Value::as_str).unwrap_or_default());
            }
            Some("image") | Some("file") => files += 1,
            _ => {}
        }
    }
    if files > 0 {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(if files == 1 {
            "[1 attachment]"
        } else {
            "[attachments]"
        });
    }
    (!text.trim().is_empty()).then_some(text)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.into();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn duplicate_sequences_are_not_duplicated() {
        let event = SessionWireEvent {
            event_type: "user/message".into(),
            seq: 1,
            time: 0,
            data: json!({"content":[{"type":"text","text":"hello"}],"source":{"kind":"user"}}),
            ignorable: None,
        };
        let mut projection = TranscriptProjection::default();
        projection.append_event(&event);
        projection.append_event(&event);
        assert_eq!(projection.rows.len(), 1);
    }

    #[test]
    fn snapshot_replaces_reconnect_rows() {
        let event = SessionWireEvent {
            event_type: "user/message".into(),
            seq: 2,
            time: 0,
            data: json!({"content":[{"type":"text","text":"new"}],"source":{"kind":"user"}}),
            ignorable: None,
        };
        let mut projection = TranscriptProjection::default();
        projection.apply_frame(SessionFollowFrame::Snapshot {
            cursor: 2,
            records: vec![SessionEventEntry {
                entry_type: "event".into(),
                event,
            }],
            has_more: false,
            projections: Value::Null,
            assistant_stream: None,
        });
        assert_eq!(projection.rows.len(), 1);
        assert_eq!(projection.rows[0].text, "new");
    }

    #[test]
    fn contiguous_process_rows_are_grouped() {
        let mut projection = TranscriptProjection::default();
        for (seq, name) in [(1, "read"), (2, "write")] {
            projection.append_event(&SessionWireEvent {
                event_type: "tool/call".into(),
                seq,
                time: 0,
                data: json!({"name":name}),
                ignorable: None,
            });
        }
        assert_eq!(projection.rows.len(), 1);
        assert_eq!(projection.rows[0].detail.as_deref(), Some("2 steps"));
        assert!(projection.rows[0].text.contains("Running read"));
        assert!(projection.rows[0].text.contains("Running write"));
    }
}
