//! Incremental raw Session rows with lossless Assistant stream children.

use serde_json::Value;
use std::collections::{HashMap, HashSet};

use super::stream::{
    AssistantLogStream, AssistantStreamRecord, SessionLogGroups, StreamChunk,
    expand_assistant_stream,
};
use super::table::{InspectorRecord, InspectorRow};
use super::targets::{InspectorChatTarget, InspectorPickTarget, session_log_chat_target};

/// Original Session event shape needed by the Inspector; unknown merge-extensible data stays JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorSessionEvent {
    pub seq: u64,
    pub kind: String,
    pub time: f64,
    pub data: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InspectorLogEntry {
    Durable(InspectorSessionEvent),
    Transient(InspectorSessionEvent),
}

impl InspectorLogEntry {
    pub fn event(&self) -> &InspectorSessionEvent {
        match self {
            Self::Durable(event) | Self::Transient(event) => event,
        }
    }

    pub fn transient(&self) -> bool {
        matches!(self, Self::Transient(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum InspectorLogChange {
    Reset,
    Append {
        entries: Vec<InspectorLogEntry>,
    },
    SettleAssistant {
        attempt_id: String,
        entry: Option<InspectorLogEntry>,
    },
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InspectorEventWindow {
    pub revision: i64,
    pub entries: Vec<InspectorLogEntry>,
    pub change: InspectorLogChange,
}

#[derive(Clone, Debug)]
struct LogRoot {
    row: InspectorRow,
    entry: InspectorLogEntry,
    stream: Option<AssistantLogStream>,
    ordinal: usize,
    offset: usize,
}

/// Original owning event and, for an Assistant child row, its selected stream chunk.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionLogAnchor {
    pub event: InspectorSessionEvent,
    pub chunk: Option<StreamChunk>,
}

/// Session-owned log projection; row identities survive live-to-durable settlement while loaded.
pub struct SessionLogModel {
    rows: Vec<InspectorRow>,
    records: HashMap<String, Option<InspectorRecord>>,
    roots: Vec<LogRoot>,
    attempts: HashMap<String, usize>,
    groups: SessionLogGroups,
    settled_roots: HashMap<u64, String>,
    expanded_streams: HashMap<String, Vec<super::stream::TimedStreamChunk>>,
    revision: i64,
}

impl SessionLogModel {
    pub fn new(window: &InspectorEventWindow) -> Self {
        let mut model = Self {
            rows: Vec::new(),
            records: HashMap::new(),
            roots: Vec::new(),
            attempts: HashMap::new(),
            groups: SessionLogGroups::new(),
            settled_roots: HashMap::new(),
            expanded_streams: HashMap::new(),
            revision: -1,
        };
        model.accept(window);
        model
    }

    pub fn rows(&self) -> &[InspectorRow] {
        &self.rows
    }

    pub fn row(&self, key: &str) -> Option<&InspectorRecord> {
        self.records.get(key).and_then(Option::as_ref)
    }

    /// Recover an event's placement without interpreting formatted table cells.
    pub fn chat_anchor(&mut self, key: &str) -> Option<SessionLogAnchor> {
        let root = self.roots.iter().find(|root| {
            root.row.key == key
                || (root.stream.is_some() && key.starts_with(&format!("{}/chunk:", root.row.key)))
        })?;
        let record = self.row(key)?;
        let chunk = if root.row.key == key {
            None
        } else {
            serde_json::from_value::<StreamChunk>(record.value.clone()).ok()
        };
        Some(SessionLogAnchor {
            event: root.entry.event().clone(),
            chunk,
        })
    }

    /// Resolve a picked Chat object in the loaded log, without creating synthetic records.
    pub fn pick(&mut self, target: &InspectorPickTarget) -> Option<String> {
        let entries: Vec<InspectorLogEntry> =
            self.roots.iter().map(|root| root.entry.clone()).collect();
        let same_step = |entry: &InspectorLogEntry| {
            let data = &entry.event().data;
            target.turn.is_some()
                && data.get("turn").and_then(Value::as_u64) == target.turn
                && (target.step.is_none()
                    || data.get("step").and_then(Value::as_u64) == target.step)
        };
        let find = |predicate: &dyn Fn(&InspectorLogEntry) -> bool| {
            entries.iter().find(|entry| predicate(entry))
        };
        let call = target.call_id.as_ref().and_then(|call_id| {
            find(&|entry| {
                entry.event().kind == "tool/call"
                    && entry.event().data.get("callId").and_then(Value::as_str) == Some(call_id)
            })
        });
        let anchor = target
            .anchor_seq
            .and_then(|seq| entries.iter().find(|entry| entry.event().seq == seq));
        let assistant = if target.node_kind.as_deref() == Some("assistant-step") {
            entries.iter().rev().find(|entry| {
                same_step(entry)
                    && (matches!(
                        entry.event().kind.as_str(),
                        "assistant/message" | "assistant/attempt"
                    ) || entry.transient())
            })
        } else {
            None
        };
        let step = target
            .step
            .and_then(|_| find(&|entry| entry.event().kind == "step/start" && same_step(entry)));
        let turn = target.turn.and_then(|turn| {
            find(&|entry| {
                entry.event().kind == "turn/start"
                    && entry.event().data.get("turn").and_then(Value::as_u64) == Some(turn)
            })
        });
        let entry = call
            .or(anchor)
            .or(assistant)
            .or(step)
            .or(turn)
            .or_else(|| entries.iter().find(|entry| same_step(entry)))?;
        let key = if entry.transient() {
            format!(
                "attempt:{}",
                entry
                    .event()
                    .data
                    .get("attemptId")
                    .and_then(Value::as_str)?
            )
        } else {
            self.settled_roots
                .get(&entry.event().seq)
                .cloned()
                .unwrap_or_else(|| format!("event:{}", entry.event().seq))
        };
        if target.group_part.as_deref() == Some("reasoning") {
            for row in &self.rows {
                if row.parent.as_deref() != Some(&key) {
                    continue;
                }
                let Some(record) = self.row(&row.key) else {
                    continue;
                };
                if record.value.get("type").and_then(Value::as_str) == Some("block-start")
                    && record.value.get("blockType").and_then(Value::as_str) == Some("reasoning")
                {
                    return Some(row.key.clone());
                }
            }
        }
        Some(key)
    }

    /// Accept one source window. Append revisions preserve live identities; every other
    /// change rebuilds the projection and prunes records no longer present.
    pub fn accept(&mut self, window: &InspectorEventWindow) {
        if window.revision == self.revision {
            return;
        }
        if let InspectorLogChange::SettleAssistant { attempt_id, entry } = &window.change {
            if let Some(entry) = entry {
                let parent = format!("attempt:{attempt_id}");
                if self.attempts.contains_key(&parent) {
                    self.settled_roots.insert(entry.event().seq, parent);
                }
            }
        }
        let append = window.revision == self.revision + 1
            && matches!(window.change, InspectorLogChange::Append { .. });
        if !append {
            self.roots.clear();
            self.attempts.clear();
            self.groups = SessionLogGroups::new();
            self.rows.clear();
        }
        let entries: Vec<InspectorLogEntry> = if append {
            match &window.change {
                InspectorLogChange::Append { entries } => entries.clone(),
                _ => Vec::new(),
            }
        } else {
            window.entries.clone()
        };
        for entry in entries {
            self.add(entry);
        }
        self.revision = window.revision;
        if !append {
            self.prune();
        }
    }

    fn prune(&mut self) {
        let retained: HashSet<String> = self.rows.iter().map(|row| row.key.clone()).collect();
        self.settled_roots.retain(|_, key| retained.contains(key));
        self.records.retain(|key, record| {
            if retained.contains(key) {
                true
            } else {
                *record = None;
                false
            }
        });
    }

    fn root(
        &mut self,
        key: String,
        entry: InspectorLogEntry,
        stream: Option<AssistantLogStream>,
    ) -> usize {
        let row = self.groups.append(
            &InspectorRow {
                key,
                parent: None,
                depth: 0,
                disclosure: None,
            },
            &entry.event().kind,
        );
        let ordinal = self.roots.len();
        let offset = self.rows.len();
        self.roots.push(LogRoot {
            row: row.clone(),
            entry,
            stream,
            ordinal,
            offset,
        });
        self.rows.push(row);
        ordinal
    }

    fn add(&mut self, entry: InspectorLogEntry) {
        if entry.transient() {
            let event = entry.event().clone();
            let Some(attempt_id) = event
                .data
                .get("attemptId")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                return;
            };
            let parent = format!("attempt:{attempt_id}");
            let root_index = match self.attempts.get(&parent).copied() {
                Some(index) => index,
                None => {
                    let index = self.root(
                        parent.clone(),
                        entry.clone(),
                        Some(AssistantLogStream::new(parent.clone())),
                    );
                    self.attempts.insert(parent.clone(), index);
                    index
                }
            };
            let turn = event.data.get("turn").and_then(Value::as_u64).unwrap_or(0);
            let step = event.data.get("step").and_then(Value::as_u64).unwrap_or(0);
            let location = format!("{turn}/{step}");
            if let Some(chunk_value) = event.data.get("chunk") {
                if let Ok(chunk) = serde_json::from_value::<StreamChunk>(chunk_value.clone()) {
                    self.add_chunk(root_index, event.time, &chunk, &location);
                }
            }
            let chunks = self.roots[root_index]
                .stream
                .as_ref()
                .map(AssistantLogStream::len)
                .unwrap_or(0);
            self.put(
                parent,
                InspectorRecord {
                    kind: "assistant/live".to_owned(),
                    identity: attempt_id,
                    location,
                    time: Some(event.time),
                    value: serde_json::json!({
                        "attemptId": event.data.get("attemptId"),
                        "turn": event.data.get("turn"),
                        "step": event.data.get("step"),
                        "chunks": chunks,
                    }),
                    summary: None,
                    collapsed_summary: None,
                },
            );
            return;
        }
        let event = entry.event().clone();
        let key = self
            .settled_roots
            .get(&event.seq)
            .cloned()
            .unwrap_or_else(|| format!("event:{}", event.seq));
        let turn = event.data.get("turn").and_then(Value::as_u64);
        let step = event.data.get("step").and_then(Value::as_u64);
        let location = turn.map_or(String::new(), |turn| {
            format!(
                "{turn}{}",
                step.map_or(String::new(), |step| format!("/{step}"))
            )
        });
        self.put(
            key.clone(),
            InspectorRecord {
                kind: event.kind.clone(),
                identity: event.seq.to_string(),
                time: Some(event.time),
                location: location.clone(),
                value: serde_json::json!({
                    "seq": event.seq,
                    "type": event.kind,
                    "time": event.time,
                    "data": event.data,
                }),
                summary: None,
                collapsed_summary: None,
            },
        );
        if matches!(
            event.kind.as_str(),
            "assistant/message" | "assistant/attempt"
        ) {
            let root_index = self.root(
                key.clone(),
                entry.clone(),
                Some(AssistantLogStream::new(key.clone())),
            );
            let stream_key = serde_json::to_string(&event.data.get("stream")).unwrap_or_default();
            if !self.expanded_streams.contains_key(&stream_key) {
                if let Some(stream_value) = event.data.get("stream") {
                    if let Ok(stream) =
                        serde_json::from_value::<Vec<AssistantStreamRecord>>(stream_value.clone())
                    {
                        self.expanded_streams
                            .insert(stream_key.clone(), expand_assistant_stream(&stream));
                    }
                }
            }
            if let Some(chunks) = self.expanded_streams.get(&stream_key).cloned() {
                for item in chunks {
                    self.add_chunk(root_index, item.time, &item.chunk, &location);
                }
            }
        } else {
            self.root(key, entry, None);
        }
    }

    fn add_chunk(
        &mut self,
        root_index: usize,
        time: f64,
        chunk: &StreamChunk,
        location: &str,
    ) -> usize {
        let root = &mut self.roots[root_index];
        let Some(stream) = &mut root.stream else {
            return 0;
        };
        let appended = stream.append(chunk);
        let insertion = root.offset + 1 + appended.position;
        let mut row = appended.row.clone();
        row.depth += root.row.depth;
        self.rows.insert(insertion.min(self.rows.len()), row);
        if let Some((header_position, header_row)) = appended.header {
            let index = root.offset + 1 + header_position;
            if index < self.rows.len() {
                let mut header_row = header_row;
                header_row.depth += root.row.depth;
                self.rows[index] = header_row;
            }
        }
        for ordinal in root.ordinal + 1..self.roots.len() {
            self.roots[ordinal].offset += 1;
        }
        self.put(
            appended.key,
            InspectorRecord {
                kind: chunk.kind().to_owned(),
                identity: appended.index.to_string(),
                time: Some(time),
                location: location.to_owned(),
                value: serde_json::to_value(chunk).unwrap_or(Value::Null),
                summary: None,
                collapsed_summary: None,
            },
        );
        if let Some((collapsed_key, summary)) = appended.collapsed {
            if let Some(Some(previous)) = self.records.get(&collapsed_key).cloned() {
                if previous.collapsed_summary.as_deref() != Some(summary.as_str()) {
                    self.put(
                        collapsed_key,
                        InspectorRecord {
                            collapsed_summary: Some(summary),
                            ..previous
                        },
                    );
                }
            }
        }
        self.roots[root_index]
            .stream
            .as_ref()
            .map(AssistantLogStream::len)
            .unwrap_or(0)
    }

    fn put(&mut self, key: String, record: InspectorRecord) {
        match self.records.get(&key) {
            Some(Some(existing)) if existing.value == record.value => {}
            _ => {
                self.records.insert(key, Some(record));
            }
        }
    }

    /// Project a selected row to target-owned Chat coordinates.
    pub fn log_chat_target(&mut self, key: &str) -> Option<InspectorChatTarget> {
        let anchor = self.chat_anchor(key)?;
        Some(session_log_chat_target(
            &anchor.event.kind,
            &anchor.event.data,
            anchor.event.seq,
            anchor.chunk.as_ref(),
        ))
    }
}
