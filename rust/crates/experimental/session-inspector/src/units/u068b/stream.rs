//! Block-indexed hierarchy for live and durable Assistant streams, plus Turn/Step grouping.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

use super::format::INSPECTOR_PREVIEW_LIMIT;
use super::table::InspectorRow;

/// Raw streaming protocol emitted by adapters. Composite blocks, token usage, and replay
/// envelopes remain lossless JSON so this Inspector never interprets provider-owned data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum StreamChunk {
    #[serde(rename = "block-start")]
    BlockStart {
        index: u64,
        #[serde(rename = "blockType")]
        block_type: String,
    },
    #[serde(rename = "text-delta")]
    TextDelta { index: u64, text: String },
    #[serde(rename = "reasoning-delta")]
    ReasoningDelta { index: u64, text: String },
    #[serde(rename = "tool-call-delta")]
    ToolCallDelta {
        index: u64,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "argumentsDelta")]
        arguments_delta: String,
    },
    #[serde(rename = "block-end")]
    BlockEnd { index: u64, block: Value },
    #[serde(rename = "usage")]
    Usage { usage: Value },
    #[serde(rename = "finish")]
    Finish {
        reason: String,
        #[serde(
            rename = "replayState",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        replay_state: Option<Value>,
    },
}

impl StreamChunk {
    pub fn block_index(&self) -> Option<u64> {
        match self {
            Self::BlockStart { index, .. }
            | Self::TextDelta { index, .. }
            | Self::ReasoningDelta { index, .. }
            | Self::ToolCallDelta { index, .. }
            | Self::BlockEnd { index, .. } => Some(*index),
            Self::Usage { .. } | Self::Finish { .. } => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::BlockStart { .. } => "block-start",
            Self::TextDelta { .. } => "text-delta",
            Self::ReasoningDelta { .. } => "reasoning-delta",
            Self::ToolCallDelta { .. } => "tool-call-delta",
            Self::BlockEnd { .. } => "block-end",
            Self::Usage { .. } => "usage",
            Self::Finish { .. } => "finish",
        }
    }
}

#[derive(Clone, Debug)]
struct StreamEntry {
    row: InspectorRow,
    offset: usize,
    children: usize,
    reasoning_text: Option<String>,
}

/// Result of appending one original stream chunk.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantStreamAppend {
    pub key: String,
    pub index: usize,
    pub position: usize,
    pub row: InspectorRow,
    pub header: Option<(usize, InspectorRow)>,
    pub collapsed: Option<(String, String)>,
}

/// Keeps original delta rows under their blocks and a bounded reasoning prefix for folded headers.
#[derive(Clone, Debug)]
pub struct AssistantLogStream {
    parent: String,
    blocks: HashMap<u64, StreamEntry>,
    count: usize,
}

impl AssistantLogStream {
    pub fn new(parent: impl Into<String>) -> Self {
        Self {
            parent: parent.into(),
            blocks: HashMap::new(),
            count: 0,
        }
    }

    /// Count all received chunks, including children of folded blocks.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Add one original chunk and update the matching block's disclosure state.
    pub fn append(&mut self, chunk: &StreamChunk) -> AssistantStreamAppend {
        let index = self.count;
        self.count += 1;
        let key = format!("{}/chunk:{index}", self.parent);
        let mut position = index;
        let mut row = InspectorRow {
            key: key.clone(),
            parent: Some(self.parent.clone()),
            depth: 1,
            disclosure: None,
        };
        let mut header = None;
        let mut collapsed = None;
        if let StreamChunk::BlockStart {
            index: block_index,
            block_type,
        } = chunk
        {
            row.disclosure = Some(super::table::InspectorDisclosureState::Open);
            self.blocks.insert(
                *block_index,
                StreamEntry {
                    row: row.clone(),
                    offset: index,
                    children: 0,
                    reasoning_text: (block_type == "reasoning").then(String::new),
                },
            );
        } else if let Some(block_index) = chunk.block_index() {
            let block_mutation = self.blocks.get_mut(&block_index).map(|block| {
                position = block.offset + 1 + block.children;
                block.children += 1;
                row.parent = Some(block.row.key.clone());
                row.depth = 2;
                if let (StreamChunk::ReasoningDelta { text, .. }, Some(reasoning)) =
                    (chunk, &mut block.reasoning_text)
                {
                    reasoning.push_str(text);
                    *reasoning = reasoning.chars().take(INSPECTOR_PREVIEW_LIMIT).collect();
                }
                if matches!(chunk, StreamChunk::BlockEnd { .. }) {
                    block.row.disclosure = Some(super::table::InspectorDisclosureState::Closed);
                    header = Some((block.offset, block.row.clone()));
                }
                (
                    block.offset,
                    block.row.key.clone(),
                    block.reasoning_text.clone(),
                )
            });
            if let Some((block_offset, block_key, reasoning)) = block_mutation {
                for (following_index, following) in self.blocks.iter_mut() {
                    if *following_index != block_index && following.offset > block_offset {
                        following.offset += 1;
                    }
                }
                if let Some(reasoning) = reasoning {
                    collapsed = Some((
                        block_key,
                        format!(
                            "blockType: reasoning{}",
                            if reasoning.is_empty() {
                                String::new()
                            } else {
                                format!(" · {reasoning}")
                            }
                        )
                        .chars()
                        .take(INSPECTOR_PREVIEW_LIMIT)
                        .collect::<String>(),
                    ));
                }
            }
        }
        AssistantStreamAppend {
            key,
            index,
            position,
            row,
            header,
            collapsed,
        }
    }
}

/// One ordered pass over the loaded log; missing starts do not create synthetic headers.
#[derive(Default)]
pub struct SessionLogGroups {
    turn: Option<InspectorRow>,
    step: Option<InspectorRow>,
}

impl SessionLogGroups {
    pub fn new() -> Self {
        Self::default()
    }

    /// Place a record inside its open Step or Turn, retaining end records as final children.
    pub fn append(&mut self, row: &InspectorRow, event_type: &str) -> InspectorRow {
        match event_type {
            "turn/start" => {
                self.step = None;
                let mut grouped = row.clone();
                grouped.disclosure = Some(super::table::InspectorDisclosureState::Open);
                self.turn = Some(grouped.clone());
                grouped
            }
            "step/start" => {
                let mut grouped = self.child(row, self.turn.as_ref());
                grouped.disclosure = Some(super::table::InspectorDisclosureState::Open);
                self.step = Some(grouped.clone());
                grouped
            }
            "step/end" => {
                let result = self.child(row, self.step.as_ref().or(self.turn.as_ref()));
                self.step = None;
                result
            }
            "turn/end" => {
                let result = self.child(row, self.turn.as_ref());
                self.step = None;
                self.turn = None;
                result
            }
            _ => self.child(row, self.step.as_ref().or(self.turn.as_ref())),
        }
    }

    fn child(&self, row: &InspectorRow, parent: Option<&InspectorRow>) -> InspectorRow {
        match parent {
            None => row.clone(),
            Some(parent) => {
                let mut row = row.clone();
                row.parent = Some(parent.key.clone());
                row.depth = parent.depth + 1;
                row
            }
        }
    }
}

/// One model chunk paired with its original Session timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedStreamChunk {
    pub time: f64,
    pub chunk: StreamChunk,
}

/// Lossless compact records embedded in durable Assistant attempt events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum AssistantStreamRecord {
    #[serde(rename = "text-chunks")]
    TextChunks {
        time0: f64,
        index: u64,
        dt: Vec<f64>,
        texts: Vec<String>,
    },
    #[serde(rename = "reasoning-chunks")]
    ReasoningChunks {
        time0: f64,
        index: u64,
        dt: Vec<f64>,
        texts: Vec<String>,
    },
    #[serde(rename = "tool-call-chunks")]
    ToolCallChunks {
        time0: f64,
        index: u64,
        dt: Vec<f64>,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        args: Vec<String>,
    },
    #[serde(rename = "chunk")]
    Chunk { time: f64, chunk: StreamChunk },
}

/// Expand compact delta runs into original timed stream chunks.
pub fn expand_assistant_stream(stream: &[AssistantStreamRecord]) -> Vec<TimedStreamChunk> {
    let mut chunks = Vec::new();
    for record in stream {
        match record {
            AssistantStreamRecord::Chunk { time, chunk } => chunks.push(TimedStreamChunk {
                time: *time,
                chunk: chunk.clone(),
            }),
            AssistantStreamRecord::TextChunks {
                time0,
                index,
                dt,
                texts,
            }
            | AssistantStreamRecord::ReasoningChunks {
                time0,
                index,
                dt,
                texts,
            } => {
                let reasoning = matches!(record, AssistantStreamRecord::ReasoningChunks { .. });
                let mut time = *time0;
                for (member_index, text) in texts.iter().enumerate() {
                    if member_index > 0 {
                        time += dt.get(member_index - 1).copied().unwrap_or(0.0);
                    }
                    chunks.push(TimedStreamChunk {
                        time,
                        chunk: if reasoning {
                            StreamChunk::ReasoningDelta {
                                index: *index,
                                text: text.clone(),
                            }
                        } else {
                            StreamChunk::TextDelta {
                                index: *index,
                                text: text.clone(),
                            }
                        },
                    });
                }
            }
            AssistantStreamRecord::ToolCallChunks {
                time0,
                index,
                dt,
                id,
                name,
                args,
            } => {
                let mut time = *time0;
                for (member_index, arguments_delta) in args.iter().enumerate() {
                    if member_index > 0 {
                        time += dt.get(member_index - 1).copied().unwrap_or(0.0);
                    }
                    chunks.push(TimedStreamChunk {
                        time,
                        chunk: StreamChunk::ToolCallDelta {
                            index: *index,
                            id: id.clone(),
                            name: name.clone(),
                            arguments_delta: arguments_delta.clone(),
                        },
                    });
                }
            }
        }
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_stream_expands_with_original_offsets() {
        let expanded = expand_assistant_stream(&[AssistantStreamRecord::TextChunks {
            time0: 100.0,
            index: 2,
            dt: vec![25.0, 50.0],
            texts: vec!["a".into(), "b".into(), "c".into()],
        }]);
        assert_eq!(expanded.len(), 3);
        assert_eq!(expanded[2].time, 175.0);
        assert!(
            matches!(&expanded[1].chunk, StreamChunk::TextDelta { index: 2, text } if text == "b")
        );
    }

    #[test]
    fn durable_groups_retain_end_records_in_turn() {
        let mut groups = SessionLogGroups::new();
        let row = |key: &str| InspectorRow {
            key: key.into(),
            parent: None,
            depth: 0,
            disclosure: None,
        };
        let turn = groups.append(&row("turn"), "turn/start");
        let step = groups.append(&row("step"), "step/start");
        let end = groups.append(&row("end"), "step/end");
        assert_eq!(end.parent.as_deref(), Some(step.key.as_str()));
        assert_eq!(step.parent.as_deref(), Some(turn.key.as_str()));
    }
}
