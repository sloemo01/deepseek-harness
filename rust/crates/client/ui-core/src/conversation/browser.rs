//! Neutral transcript event folding and row projection.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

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

/// Structured row content. `Raw` is user/model/tool data; every other variant
/// is product chrome that renderers must translate through typed dictionaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptRowContent {
    Raw(String),
    UserMessage { text: String, attachments: usize },
    ToolRunning { name: String },
    ToolResult { text: Option<String> },
    ToolLifecycle { event: String },
    TurnStarted,
    TurnFinished,
    CommandRunning { name: String },
    CommandFinished { text: Option<String> },
    AgentError { message: Option<String> },
    ToolCalling { name: String },
    Group(Vec<TranscriptRowContent>),
}

impl TranscriptRowContent {
    /// Raw text when this content is exactly one data payload. Template and
    /// grouped content intentionally have no raw-text interpretation.
    pub fn raw_text(&self) -> Option<&str> {
        match self {
            Self::Raw(text) => Some(text),
            Self::UserMessage { text, .. } if !text.is_empty() => Some(text),
            _ => None,
        }
    }
}

/// Machine-readable row metadata. Renderers translate these variants through
/// the locale catalog rather than treating projection internals as copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptRowDetail {
    ProcessSteps(usize),
    Streaming,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptRow {
    pub key: String,
    pub kind: TranscriptRowKind,
    pub content: TranscriptRowContent,
    pub detail: Option<TranscriptRowDetail>,
    pub seq: Option<i64>,
    pub streaming: bool,
}

impl TranscriptRow {
    fn durable(
        kind: TranscriptRowKind,
        seq: i64,
        ordinal: usize,
        content: TranscriptRowContent,
    ) -> Self {
        Self {
            key: format!("seq:{seq}:{ordinal}"),
            kind,
            content,
            detail: None,
            seq: Some(seq),
            streaming: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct LiveStreamBlock {
    kind: Option<TranscriptRowKind>,
    text: String,
    tool_name: Option<String>,
}

/// Reconnect-safe transcript projection. A snapshot replaces durable state;
/// event sequence numbers are never appended twice. Cursorless assistant stream
/// rows are transient and vanish when their attempt commits or is abandoned.
#[derive(Clone, Debug, Default)]
pub struct TranscriptProjection {
    pub rows: Vec<TranscriptRow>,
    seen_sequences: HashSet<i64>,
    live_attempt_id: Option<String>,
    live_blocks: BTreeMap<usize, LiveStreamBlock>,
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
                self.live_attempt_id = None;
                self.live_blocks.clear();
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
            self.clear_live();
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
                let existing =
                    std::mem::replace(&mut last.content, TranscriptRowContent::Group(Vec::new()));
                last.content = match existing {
                    TranscriptRowContent::Group(mut entries) => {
                        entries.push(row.content);
                        TranscriptRowContent::Group(entries)
                    }
                    first => TranscriptRowContent::Group(vec![first, row.content]),
                };
                let count = match last.detail {
                    Some(TranscriptRowDetail::ProcessSteps(count)) => count,
                    _ => 1,
                } + 1;
                last.detail = Some(TranscriptRowDetail::ProcessSteps(count));
                continue;
            }
            self.rows.push(row);
        }
    }

    fn live_committed_by(&self, event: &SessionWireEvent) -> bool {
        self.live_attempt_id.is_some()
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
            .unwrap_or("live")
            .to_owned();
        self.start_live_attempt(&attempt_id);
        if let Some(items) = active.get("stream").and_then(Value::as_array) {
            for item in items {
                for chunk in expand_compact_stream_record(item) {
                    self.apply_stream_chunk(&chunk);
                }
            }
        }
        self.sync_live_rows();
    }

    fn apply_assistant_frame(&mut self, frame: &Value) {
        match frame.get("type").and_then(Value::as_str) {
            Some("start") => {
                let id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .unwrap_or("live");
                self.start_live_attempt(id);
            }
            Some("chunk") => {
                let id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .unwrap_or("live");
                if self.live_attempt_id.as_deref() != Some(id) {
                    self.start_live_attempt(id);
                }
                self.apply_stream_chunk(frame.get("chunk").unwrap_or(&Value::Null));
                self.sync_live_rows();
            }
            Some("end") => {
                let id = frame
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .unwrap_or("live");
                if self.live_attempt_id.as_deref() == Some(id) {
                    self.clear_live();
                }
            }
            _ => {}
        }
    }

    fn start_live_attempt(&mut self, attempt_id: &str) {
        self.clear_live();
        self.live_attempt_id = Some(attempt_id.to_owned());
        self.live_blocks.clear();
    }

    fn clear_live(&mut self) {
        self.rows.retain(|row| !row.key.starts_with("live:"));
        self.live_attempt_id = None;
        self.live_blocks.clear();
    }

    fn apply_stream_chunk(&mut self, chunk: &Value) {
        let index = chunk.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        let block = self.live_blocks.entry(index).or_default();
        match chunk.get("type").and_then(Value::as_str) {
            Some("block-start") => {
                block.kind = Some(match chunk.get("blockType").and_then(Value::as_str) {
                    Some("reasoning") => TranscriptRowKind::Reasoning,
                    Some("tool-call") => TranscriptRowKind::Process,
                    _ => TranscriptRowKind::Assistant,
                });
            }
            Some("text-delta") => {
                block.kind.get_or_insert(TranscriptRowKind::Assistant);
                if let Some(text) = chunk.get("text").and_then(Value::as_str) {
                    block.text.push_str(text);
                }
            }
            Some("reasoning-delta") => {
                block.kind = Some(TranscriptRowKind::Reasoning);
                if let Some(text) = chunk.get("text").and_then(Value::as_str) {
                    block.text.push_str(text);
                }
            }
            Some("tool-call-delta") => {
                block.kind = Some(TranscriptRowKind::Process);
                block.tool_name = Some(
                    chunk
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .into(),
                );
            }
            Some("block-end") => {
                let end_block = chunk.get("block").unwrap_or(&Value::Null);
                match end_block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        block.kind = Some(TranscriptRowKind::Assistant);
                        block.text = end_block
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                    }
                    Some("reasoning") => {
                        block.kind = Some(TranscriptRowKind::Reasoning);
                        block.text = end_block
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                    }
                    Some("tool-call") => {
                        block.kind = Some(TranscriptRowKind::Process);
                        block.tool_name = Some(
                            end_block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .into(),
                        );
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn sync_live_rows(&mut self) {
        let Some(attempt_id) = self.live_attempt_id.clone() else {
            return;
        };
        self.rows.retain(|row| !row.key.starts_with("live:"));
        for (index, block) in &self.live_blocks {
            if block.text.trim().is_empty() && block.tool_name.is_none() {
                continue;
            }
            let kind = block.kind.clone().unwrap_or(TranscriptRowKind::Assistant);
            let content = if kind == TranscriptRowKind::Process {
                TranscriptRowContent::ToolCalling {
                    name: block.tool_name.clone().unwrap_or_else(|| "tool".into()),
                }
            } else {
                TranscriptRowContent::Raw(block.text.clone())
            };
            self.rows.push(TranscriptRow {
                key: format!("live:{attempt_id}:{index}"),
                kind,
                content,
                detail: Some(TranscriptRowDetail::Streaming),
                seq: None,
                streaming: true,
            });
        }
    }
}

fn expand_compact_stream_record(record: &Value) -> Vec<Value> {
    match record.get("type").and_then(Value::as_str) {
        Some("chunk") => record.get("chunk").cloned().into_iter().collect::<Vec<_>>(),
        Some("text-chunks") | Some("reasoning-chunks") => {
            let delta_type = if record.get("type").and_then(Value::as_str) == Some("text-chunks") {
                "text-delta"
            } else {
                "reasoning-delta"
            };
            let index = record.get("index").cloned().unwrap_or(json!(0));
            record
                .get("texts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|text| json!({"type":delta_type,"index":index,"text":text}))
                .collect()
        }
        Some("tool-call-chunks") => {
            let index = record.get("index").cloned().unwrap_or(json!(0));
            let id = record.get("id").cloned().unwrap_or(Value::Null);
            let name = record.get("name").cloned();
            record
                .get("args")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|arguments| {
                    let mut chunk = json!({
                        "type":"tool-call-delta",
                        "index":index,
                        "id":id,
                        "argumentsDelta":arguments,
                    });
                    if let Some(name) = &name {
                        chunk["name"] = name.clone();
                    }
                    chunk
                })
                .collect()
        }
        _ => Vec::new(),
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
            message_content(data.get("content"))
                .map(|content| {
                    vec![TranscriptRow::durable(
                        TranscriptRowKind::User,
                        event.seq,
                        0,
                        TranscriptRowContent::UserMessage {
                            text: content.text,
                            attachments: content.files,
                        },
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
                TranscriptRowContent::ToolRunning { name: name.into() },
            )]
        }
        "tool/result" => {
            let is_error = data
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let text = content_plain_text(data.get("content")).map(|text| truncate(&text, 400));
            vec![TranscriptRow::durable(
                if is_error {
                    TranscriptRowKind::Error
                } else {
                    TranscriptRowKind::Process
                },
                event.seq,
                0,
                TranscriptRowContent::ToolResult { text },
            )]
        }
        kind if kind.starts_with("tool/") => {
            let label = kind.strip_prefix("tool/").unwrap_or(kind).replace('-', " ");
            vec![TranscriptRow::durable(
                TranscriptRowKind::Process,
                event.seq,
                0,
                TranscriptRowContent::ToolLifecycle { event: label },
            )]
        }
        "turn/start" => vec![TranscriptRow::durable(
            TranscriptRowKind::Notice,
            event.seq,
            0,
            TranscriptRowContent::TurnStarted,
        )],
        "turn/end" => vec![TranscriptRow::durable(
            TranscriptRowKind::Notice,
            event.seq,
            0,
            TranscriptRowContent::TurnFinished,
        )],
        "command/run" => vec![TranscriptRow::durable(
            TranscriptRowKind::Process,
            event.seq,
            0,
            TranscriptRowContent::CommandRunning {
                name: data
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("command")
                    .into(),
            },
        )],
        "command/done" => vec![TranscriptRow::durable(
            if data.get("kind").and_then(Value::as_str) == Some("error") {
                TranscriptRowKind::Error
            } else {
                TranscriptRowKind::Process
            },
            event.seq,
            0,
            TranscriptRowContent::CommandFinished {
                text: data.get("text").and_then(Value::as_str).map(Into::into),
            },
        )],
        "session/error" | "agent/error" => vec![TranscriptRow::durable(
            TranscriptRowKind::Error,
            event.seq,
            0,
            TranscriptRowContent::AgentError {
                message: data.get("message").and_then(Value::as_str).map(Into::into),
            },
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
                TranscriptRowContent::Raw(
                    block
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                ),
            )),
            Some("reasoning") => rows.push(TranscriptRow::durable(
                TranscriptRowKind::Reasoning,
                event.seq,
                ordinal,
                TranscriptRowContent::Raw(
                    block
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                ),
            )),
            Some("tool-call") => rows.push(TranscriptRow::durable(
                TranscriptRowKind::Process,
                event.seq,
                ordinal,
                TranscriptRowContent::ToolCalling {
                    name: block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .into(),
                },
            )),
            _ => {}
        }
    }
    rows
}

struct MessageContent {
    text: String,
    files: usize,
}

fn content_parts(content: Option<&Value>) -> Option<(String, usize)> {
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
    (!text.trim().is_empty() || files > 0).then_some((text, files))
}

fn message_content(content: Option<&Value>) -> Option<MessageContent> {
    content_parts(content).map(|(text, files)| MessageContent { text, files })
}

fn content_plain_text(content: Option<&Value>) -> Option<String> {
    content_parts(content).and_then(|(text, _)| (!text.trim().is_empty()).then_some(text))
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
        assert_eq!(projection.rows[0].content.raw_text(), Some("new"));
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
        assert_eq!(
            projection.rows[0].detail,
            Some(TranscriptRowDetail::ProcessSteps(2))
        );
        let TranscriptRowContent::Group(entries) = &projection.rows[0].content else {
            panic!("contiguous process rows must group");
        };
        assert_eq!(
            entries,
            &[
                TranscriptRowContent::ToolRunning {
                    name: "read".into()
                },
                TranscriptRowContent::ToolRunning {
                    name: "write".into()
                },
            ]
        );
    }

    #[test]
    fn live_tool_call_rows_are_structured_instead_of_english_copy() {
        let mut projection = TranscriptProjection::default();
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"start","attemptId":"a1","revision":1,"startedAfterSeq":0,"turn":1,"step":1}),
        });
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"chunk","attemptId":"a1","revision":1,"index":0,"time":1,"chunk":{"type":"tool-call-delta","index":0,"name":"read"}}),
        });
        assert_eq!(projection.rows.len(), 1);
        assert_eq!(
            projection.rows[0].content,
            TranscriptRowContent::ToolCalling {
                name: "read".into()
            }
        );
        assert!(projection.rows[0].streaming);
    }

    #[test]
    fn user_attachments_are_structured_instead_of_english_placeholders() {
        let event = SessionWireEvent {
            event_type: "user/message".into(),
            seq: 1,
            time: 0,
            data: json!({"content":[{"type":"text","text":"look"},{"type":"image","url":"https://example.test/image.png"}],"source":{"kind":"user"}}),
            ignorable: None,
        };
        let rows = project_event(&event);
        assert_eq!(
            rows[0].content,
            TranscriptRowContent::UserMessage {
                text: "look".into(),
                attachments: 1,
            }
        );
    }

    #[test]
    fn compact_assistant_baseline_expands_text_and_reasoning() {
        let mut projection = TranscriptProjection::default();
        projection.apply_frame(SessionFollowFrame::Snapshot {
            cursor: 0,
            records: vec![],
            has_more: false,
            projections: Value::Null,
            assistant_stream: Some(json!({
                "revision": 1,
                "activeAttempt": {
                    "attemptId": "a1",
                    "startedAfterSeq": 0,
                    "turn": 1,
                    "step": 1,
                    "nextIndex": 2,
                    "stream": [
                        {"type":"text-chunks","time0":1,"index":0,"dt":[],"texts":["hel","lo"]},
                        {"type":"reasoning-chunks","time0":1,"index":1,"dt":[],"texts":["think"]}
                    ]
                }
            })),
        });
        assert_eq!(projection.rows.len(), 2);
        assert!(
            projection
                .rows
                .iter()
                .any(|row| row.kind == TranscriptRowKind::Assistant
                    && row.content.raw_text() == Some("hello"))
        );
        assert!(
            projection
                .rows
                .iter()
                .any(|row| row.kind == TranscriptRowKind::Reasoning
                    && row.content.raw_text() == Some("think"))
        );
    }

    #[test]
    fn assistant_end_retires_transient_rows() {
        let mut projection = TranscriptProjection::default();
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"start","attemptId":"a1","revision":1,"startedAfterSeq":0,"turn":1,"step":1}),
        });
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"chunk","attemptId":"a1","revision":1,"index":0,"time":1,"chunk":{"type":"text-delta","index":0,"text":"live"}}),
        });
        assert!(projection.rows.iter().any(|row| row.streaming));
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"end","attemptId":"a1","revision":1,"index":1,"outcome":{"kind":"abandoned"}}),
        });
        assert!(projection.rows.iter().all(|row| !row.streaming));
    }

    #[test]
    fn streamed_turn_reconnects_without_duplicate_rows() {
        let mut projection = TranscriptProjection::default();
        let user = SessionWireEvent {
            event_type: "user/message".into(),
            seq: 1,
            time: 1,
            data: json!({"content":[{"type":"text","text":"hello"}],"source":{"kind":"user"}}),
            ignorable: None,
        };
        let assistant = SessionWireEvent {
            event_type: "assistant/message".into(),
            seq: 2,
            time: 2,
            data: json!({"message":{"content":[{"type":"text","text":"answer"}]},"turn":1,"step":1}),
            ignorable: None,
        };
        projection.append_event(&user);
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"start","attemptId":"a1","revision":1,"startedAfterSeq":1,"turn":1,"step":1}),
        });
        projection.apply_frame(SessionFollowFrame::AssistantStream {
            frame: json!({"type":"chunk","attemptId":"a1","revision":1,"index":0,"time":2,"chunk":{"type":"text-delta","index":0,"text":"ans"}}),
        });
        assert!(projection.rows.iter().any(|row| row.streaming));
        projection.append_event(&assistant);
        projection.append_event(&assistant);
        assert_eq!(
            projection
                .rows
                .iter()
                .filter(|row| row.content.raw_text() == Some("answer"))
                .count(),
            1
        );
        assert!(projection.rows.iter().all(|row| !row.streaming));

        projection.apply_frame(SessionFollowFrame::Snapshot {
            cursor: 2,
            records: vec![
                SessionEventEntry {
                    entry_type: "event".into(),
                    event: user,
                },
                SessionEventEntry {
                    entry_type: "event".into(),
                    event: assistant,
                },
            ],
            has_more: false,
            projections: Value::Null,
            assistant_stream: None,
        });
        assert_eq!(projection.rows.len(), 2);
        assert_eq!(projection.rows[0].kind, TranscriptRowKind::User);
        assert_eq!(projection.rows[1].kind, TranscriptRowKind::Assistant);
    }
}
