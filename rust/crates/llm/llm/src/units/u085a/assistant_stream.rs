//! Lossless compact representation of one model-stream attempt and record-level readers.

use serde::{Deserialize, Serialize};

use super::assembler::BlockAssembler;
use super::types::{ContentBlock, StreamChunk, ToolCallId};

/// One model chunk paired with its original Session timestamp.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TimedStreamChunk {
    pub time: i64,
    pub chunk: StreamChunk,
}

/// Lossless compact records embedded in durable Assistant attempt events.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum AssistantStreamRecord {
    #[serde(rename = "text-chunks")]
    TextChunks {
        time0: i64,
        index: usize,
        dt: Vec<i64>,
        texts: Vec<String>,
    },
    #[serde(rename = "reasoning-chunks")]
    ReasoningChunks {
        time0: i64,
        index: usize,
        dt: Vec<i64>,
        texts: Vec<String>,
    },
    #[serde(rename = "tool-call-chunks")]
    ToolCallChunks {
        time0: i64,
        index: usize,
        dt: Vec<i64>,
        id: ToolCallId,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        args: Vec<String>,
    },
    #[serde(rename = "chunk")]
    Chunk { time: i64, chunk: StreamChunk },
}

#[derive(Clone, Debug)]
enum MutableRecord {
    Text {
        time0: i64,
        index: usize,
        dt: Vec<i64>,
        texts: Vec<String>,
        last_time: i64,
    },
    Reasoning {
        time0: i64,
        index: usize,
        dt: Vec<i64>,
        texts: Vec<String>,
        last_time: i64,
    },
    Tool {
        time0: i64,
        index: usize,
        dt: Vec<i64>,
        id: String,
        name: Option<String>,
        args: Vec<String>,
        last_time: i64,
    },
    Raw {
        time: i64,
        chunk: StreamChunk,
    },
}

impl MutableRecord {
    fn last_time(&self) -> Option<i64> {
        match self {
            Self::Text { last_time, .. }
            | Self::Reasoning { last_time, .. }
            | Self::Tool { last_time, .. } => Some(*last_time),
            Self::Raw { .. } => None,
        }
    }
}

fn valid_delta_id(id: &str, name: Option<&str>) -> bool {
    !id.is_empty() && name != Some("")
}

/// Incrementally compacts one attempt without retaining a second raw-chunk list.
#[derive(Default)]
pub struct AssistantStreamAccumulator {
    records: Vec<MutableRecord>,
}

impl AssistantStreamAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one timed chunk and return the detached timed value.
    pub fn push(&mut self, value: TimedStreamChunk) -> TimedStreamChunk {
        let time = value.time;
        let chunk = value.chunk.clone();
        match &chunk {
            StreamChunk::TextDelta { index, text }
            | StreamChunk::ReasoningDelta { index, text } => {
                let text_run = matches!(chunk, StreamChunk::TextDelta { .. });
                let mut merged = false;
                if let Some(last) = self.records.last_mut() {
                    let same_kind = matches!(
                        (&mut *last, text_run),
                        (MutableRecord::Text { .. }, true)
                            | (MutableRecord::Reasoning { .. }, false)
                    );
                    if same_kind {
                        match last {
                            MutableRecord::Text {
                                index: run_index,
                                dt,
                                texts,
                                last_time,
                                ..
                            } if *run_index == *index => {
                                dt.push(time - *last_time);
                                texts.push(text.clone());
                                *last_time = time;
                                merged = true;
                            }
                            MutableRecord::Reasoning {
                                index: run_index,
                                dt,
                                texts,
                                last_time,
                                ..
                            } if *run_index == *index => {
                                dt.push(time - *last_time);
                                texts.push(text.clone());
                                *last_time = time;
                                merged = true;
                            }
                            _ => {}
                        }
                    }
                }
                if !merged {
                    let record = if text_run {
                        MutableRecord::Text {
                            time0: time,
                            index: *index,
                            dt: vec![],
                            texts: vec![text.clone()],
                            last_time: time,
                        }
                    } else {
                        MutableRecord::Reasoning {
                            time0: time,
                            index: *index,
                            dt: vec![],
                            texts: vec![text.clone()],
                            last_time: time,
                        }
                    };
                    self.records.push(record);
                }
            }
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                if !valid_delta_id(id, name.as_deref()) {
                    self.records.push(MutableRecord::Raw {
                        time,
                        chunk: chunk.clone(),
                    });
                    return value;
                }
                let mut merged = false;
                if let Some(MutableRecord::Tool {
                    index: run_index,
                    dt,
                    id: run_id,
                    name: run_name,
                    args,
                    last_time,
                    ..
                }) = self.records.last_mut()
                {
                    if *run_index == *index && run_id == id && *run_name == *name {
                        dt.push(time - *last_time);
                        args.push(arguments_delta.clone());
                        *last_time = time;
                        merged = true;
                    }
                }
                if !merged {
                    self.records.push(MutableRecord::Tool {
                        time0: time,
                        index: *index,
                        dt: vec![],
                        id: id.clone(),
                        name: name.clone(),
                        args: vec![arguments_delta.clone()],
                        last_time: time,
                    });
                }
            }
            StreamChunk::BlockStart { .. }
            | StreamChunk::BlockEnd { .. }
            | StreamChunk::Usage { .. }
            | StreamChunk::Finish { .. } => {
                self.records.push(MutableRecord::Raw {
                    time,
                    chunk: chunk.clone(),
                });
            }
        }
        value
    }

    /// Return the current compact attempt stream.
    pub fn snapshot(&self) -> Vec<AssistantStreamRecord> {
        self.records
            .iter()
            .map(|record| match record {
                MutableRecord::Text {
                    time0,
                    index,
                    dt,
                    texts,
                    ..
                } => AssistantStreamRecord::TextChunks {
                    time0: *time0,
                    index: *index,
                    dt: dt.clone(),
                    texts: texts.clone(),
                },
                MutableRecord::Reasoning {
                    time0,
                    index,
                    dt,
                    texts,
                    ..
                } => AssistantStreamRecord::ReasoningChunks {
                    time0: *time0,
                    index: *index,
                    dt: dt.clone(),
                    texts: texts.clone(),
                },
                MutableRecord::Tool {
                    time0,
                    index,
                    dt,
                    id,
                    name,
                    args,
                    ..
                } => AssistantStreamRecord::ToolCallChunks {
                    time0: *time0,
                    index: *index,
                    dt: dt.clone(),
                    id: id.clone(),
                    name: name.clone(),
                    args: args.clone(),
                },
                MutableRecord::Raw { time, chunk } => AssistantStreamRecord::Chunk {
                    time: *time,
                    chunk: chunk.clone(),
                },
            })
            .collect()
    }
}

fn validate_run(time0: i64, dt: &[i64], members: usize, label: &str) -> Result<(), String> {
    if dt.len() + 1 != members {
        return Err(format!(
            "{label} dt length must be one less than its members"
        ));
    }
    let mut time = time0;
    for gap in dt {
        time = time
            .checked_add(*gap)
            .ok_or_else(|| format!("{label} member times must stay safe integers"))?;
    }
    Ok(())
}

fn validate_record(record: &AssistantStreamRecord) -> Result<(), String> {
    match record {
        AssistantStreamRecord::TextChunks {
            time0, dt, texts, ..
        } => {
            if texts.is_empty() {
                return Err("text-chunks texts must be non-empty".into());
            }
            validate_run(*time0, dt, texts.len(), "text-chunks")
        }
        AssistantStreamRecord::ReasoningChunks {
            time0, dt, texts, ..
        } => {
            if texts.is_empty() {
                return Err("reasoning-chunks texts must be non-empty".into());
            }
            validate_run(*time0, dt, texts.len(), "reasoning-chunks")
        }
        AssistantStreamRecord::ToolCallChunks {
            time0,
            dt,
            id,
            name,
            args,
            ..
        } => {
            if args.is_empty() {
                return Err("tool-call-chunks args must be non-empty".into());
            }
            if id.is_empty() {
                return Err("tool-call-chunks id must be a non-empty string".into());
            }
            if name.as_deref() == Some("") {
                return Err("tool-call-chunks name must be a non-empty string".into());
            }
            validate_run(*time0, dt, args.len(), "tool-call-chunks")
        }
        AssistantStreamRecord::Chunk { .. } => Ok(()),
    }
}

/// Expand compact records into the exact timed chunk sequence.
pub fn expand_assistant_stream(
    stream: &[AssistantStreamRecord],
) -> Result<Vec<TimedStreamChunk>, String> {
    let mut chunks = Vec::new();
    for record in stream {
        validate_record(record)?;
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
                for (member, text) in texts.iter().enumerate() {
                    if member > 0 {
                        time += dt[member - 1]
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
                for (member, arguments_delta) in args.iter().enumerate() {
                    if member > 0 {
                        time += dt[member - 1]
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
    Ok(chunks)
}

fn has_non_whitespace(text: &str) -> bool {
    text.chars().any(|c| !c.is_whitespace())
}

fn block_is_visible(block: &ContentBlock) -> bool {
    match block {
        ContentBlock::ToolCall { .. } => false,
        ContentBlock::Text { text } | ContentBlock::Reasoning { text } => has_non_whitespace(text),
        _ => true,
    }
}

/// Whether one chunk carries the model's first output token for latency measurement.
pub fn is_token_delta(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text, .. } | StreamChunk::ReasoningDelta { text, .. } => {
            !text.is_empty()
        }
        StreamChunk::ToolCallDelta {
            arguments_delta,
            name,
            ..
        } => !arguments_delta.is_empty() || name.is_some(),
        _ => false,
    }
}

/// Whether one chunk by itself contributes reader-visible transcript content.
pub fn is_visible_chunk(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text, .. } | StreamChunk::ReasoningDelta { text, .. } => {
            has_non_whitespace(text)
        }
        StreamChunk::BlockStart { block_type, .. } => {
            !matches!(block_type.as_str(), "text" | "reasoning" | "tool-call")
        }
        StreamChunk::BlockEnd { block, .. } => block_is_visible(block),
        _ => false,
    }
}

/// Whether one chunk carries non-whitespace text.
pub fn chunk_has_visible_text(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text, .. } => has_non_whitespace(text),
        StreamChunk::BlockEnd {
            block: ContentBlock::Text { text },
            ..
        } => has_non_whitespace(text),
        _ => false,
    }
}

fn run_members(record: &AssistantStreamRecord) -> Option<(&[String], &[i64], i64)> {
    match record {
        AssistantStreamRecord::TextChunks {
            time0, dt, texts, ..
        }
        | AssistantStreamRecord::ReasoningChunks {
            time0, dt, texts, ..
        } => Some((texts, dt, *time0)),
        AssistantStreamRecord::ToolCallChunks {
            time0, dt, args, ..
        } => Some((args, dt, *time0)),
        AssistantStreamRecord::Chunk { .. } => None,
    }
}

fn run_first_member_time(
    record: &AssistantStreamRecord,
    predicate: impl Fn(&str) -> bool,
) -> Option<i64> {
    let (fragments, dt, time0) = run_members(record)?;
    let mut time = time0;
    for (index, fragment) in fragments.iter().enumerate() {
        if index > 0 {
            time += dt[index - 1]
        }
        if predicate(fragment) {
            return Some(time);
        }
    }
    None
}

/// Time of the first member of one packed run accepted as a token.
pub fn run_first_token_time(record: &AssistantStreamRecord) -> Option<i64> {
    if matches!(
        record,
        AssistantStreamRecord::ToolCallChunks { name: Some(_), .. }
    ) {
        return run_members(record).map(|(_, _, time0)| time0);
    }
    run_first_member_time(record, |fragment| !fragment.is_empty())
}

/// Time of the first member accepted as visible content.
pub fn run_first_visible_time(record: &AssistantStreamRecord) -> Option<i64> {
    if matches!(record, AssistantStreamRecord::ToolCallChunks { .. }) {
        return None;
    }
    run_first_member_time(record, has_non_whitespace)
}

pub fn assistant_stream_first_token_time(stream: &[AssistantStreamRecord]) -> Option<i64> {
    stream.iter().find_map(|record| match record {
        AssistantStreamRecord::Chunk { time, chunk } => is_token_delta(chunk).then_some(*time),
        _ => run_first_token_time(record),
    })
}

pub fn assistant_stream_has_visible_content(stream: &[AssistantStreamRecord]) -> bool {
    stream.iter().any(|record| match record {
        AssistantStreamRecord::Chunk { chunk, .. } => is_visible_chunk(chunk),
        _ => run_first_visible_time(record).is_some(),
    })
}

pub fn assistant_stream_has_visible_text(stream: &[AssistantStreamRecord]) -> bool {
    stream.iter().any(|record| match record {
        AssistantStreamRecord::TextChunks { texts, .. } => {
            texts.iter().any(|text| has_non_whitespace(text))
        }
        AssistantStreamRecord::Chunk { chunk, .. } => chunk_has_visible_text(chunk),
        _ => false,
    })
}

/// Every raw chunk of one never-packed type, in stream order.
pub fn assistant_stream_chunks<'a>(
    stream: &'a [AssistantStreamRecord],
    chunk_type: &str,
) -> Vec<&'a StreamChunk> {
    stream
        .iter()
        .filter_map(|record| match record {
            AssistantStreamRecord::Chunk { chunk, .. } if chunk.chunk_type() == chunk_type => {
                Some(chunk)
            }
            _ => None,
        })
        .collect()
}

/// The last raw chunk of one never-packed type.
pub fn last_assistant_stream_chunk<'a>(
    stream: &'a [AssistantStreamRecord],
    chunk_type: &str,
) -> Option<&'a StreamChunk> {
    stream.iter().rev().find_map(|record| match record {
        AssistantStreamRecord::Chunk { chunk, .. } if chunk.chunk_type() == chunk_type => {
            Some(chunk)
        }
        _ => None,
    })
}

/// Every streamed text-delta fragment joined in stream order.
pub fn join_assistant_stream_text(stream: &[AssistantStreamRecord]) -> String {
    let mut out = String::new();
    for record in stream {
        match record {
            AssistantStreamRecord::TextChunks { texts, .. } => out.push_str(&texts.concat()),
            AssistantStreamRecord::Chunk {
                chunk: StreamChunk::TextDelta { text, .. },
                ..
            } => out.push_str(text),
            _ => {}
        }
    }
    out
}

/// Feed one compact stream into a block assembler without materializing members.
pub fn assemble_assistant_stream(stream: &[AssistantStreamRecord], assembler: &mut BlockAssembler) {
    for record in stream {
        match record {
            AssistantStreamRecord::Chunk { chunk, .. } => assembler.push(chunk),
            AssistantStreamRecord::TextChunks { index, texts, .. } => {
                assembler.push(&StreamChunk::TextDelta {
                    index: *index,
                    text: texts.concat(),
                })
            }
            AssistantStreamRecord::ReasoningChunks { index, texts, .. } => {
                assembler.push(&StreamChunk::ReasoningDelta {
                    index: *index,
                    text: texts.concat(),
                })
            }
            AssistantStreamRecord::ToolCallChunks {
                index,
                id,
                name,
                args,
                ..
            } => assembler.push(&StreamChunk::ToolCallDelta {
                index: *index,
                id: id.clone(),
                name: name.clone(),
                arguments_delta: args.concat(),
            }),
        }
    }
}
