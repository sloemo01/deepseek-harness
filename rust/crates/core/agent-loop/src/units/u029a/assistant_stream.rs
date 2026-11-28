//! Process-local assistant attempt framing and durable stream accumulation,
//! ported exactly from `packages/core/agent-loop/src/assistant-stream.ts`
//! together with the `BlockAssembler` / `AssistantStreamAccumulator` semantics
//! its outputs embed (`packages/llm/llm/src/{assembler,assistant-stream}.ts`).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{
    AssistantEventType, AssistantFrame, AssistantSettlement, AttemptId, BlockType, ContentBlock,
    FinishReason, ReplayState, StreamChunk, TokenUsage,
};
use dsh_core::{SessionId, SessionSeq, ToolCallId};
use dsh_prelude::chrono::Utc;

/// One compact stream record exactly as embedded in durable attempt events.
///
/// Delta runs pack consecutive same-index deltas; every other chunk is a raw
/// `chunk` record. The wire spelling follows the oracle's record union.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum AssistantStreamRecord {
    #[serde(rename = "text-chunks")]
    TextChunks {
        time0: i64,
        index: u64,
        dt: Vec<i64>,
        texts: Vec<String>,
    },
    #[serde(rename = "reasoning-chunks")]
    ReasoningChunks {
        time0: i64,
        index: u64,
        dt: Vec<i64>,
        texts: Vec<String>,
    },
    #[serde(rename = "tool-call-chunks")]
    ToolCallChunks {
        time0: i64,
        index: u64,
        dt: Vec<i64>,
        id: ToolCallId,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        args: Vec<String>,
    },
    #[serde(rename = "chunk")]
    Chunk { time: i64, chunk: StreamChunk },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunKind {
    Text,
    Reasoning,
    ToolCall,
}

#[derive(Debug)]
struct Run {
    kind: RunKind,
    time0: i64,
    index: u64,
    dt: Vec<i64>,
    pieces: Vec<String>,
    id: ToolCallId,
    name: Option<String>,
    last_time: i64,
}

#[derive(Debug)]
enum MutableRecord {
    Run(Run),
    Chunk { time: i64, chunk: StreamChunk },
}

fn safe_gap(previous: i64, next: i64) -> Option<i64> {
    let gap = next.checked_sub(previous)?;
    if previous.checked_add(gap) == Some(next) {
        Some(gap)
    } else {
        None
    }
}

/// Lossless compact representation of one model-stream attempt
/// (`AssistantStreamAccumulator`).
///
/// Packs consecutive same-index text/reasoning deltas and consecutive
/// same-index same-id same-name tool-call deltas into delta runs whenever the
/// time gap round-trips exactly; everything else stays a raw chunk record.
#[derive(Debug, Default)]
pub struct AssistantStreamAccumulator {
    records: Vec<MutableRecord>,
}

impl AssistantStreamAccumulator {
    /// Add one timed chunk to the compact attempt stream.
    pub fn push(&mut self, time: i64, chunk: StreamChunk) {
        match &chunk {
            StreamChunk::TextDelta { index, text } => {
                self.push_text_like(time, *index, text, RunKind::Text, &chunk);
            }
            StreamChunk::ReasoningDelta { index, text } => {
                self.push_text_like(time, *index, text, RunKind::Reasoning, &chunk);
            }
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                // An empty id or an explicitly empty name never packs, matching
                // the oracle's malformed-delta escape to a raw chunk record.
                if id.as_str().is_empty() || name.as_deref() == Some("") {
                    self.records.push(MutableRecord::Chunk { time, chunk });
                    return;
                }
                let gap = match self.records.last() {
                    Some(MutableRecord::Run(run))
                        if run.kind == RunKind::ToolCall
                            && run.index == *index
                            && run.id == *id
                            && run.name == *name =>
                    {
                        safe_gap(run.last_time, time)
                    }
                    _ => None,
                };
                if let Some(gap) = gap {
                    if let Some(MutableRecord::Run(run)) = self.records.last_mut() {
                        run.dt.push(gap);
                        run.pieces.push(arguments_delta.clone());
                        run.last_time = time;
                    }
                } else {
                    self.records.push(MutableRecord::Run(Run {
                        kind: RunKind::ToolCall,
                        time0: time,
                        index: *index,
                        dt: Vec::new(),
                        pieces: vec![arguments_delta.clone()],
                        id: id.clone(),
                        name: name.clone(),
                        last_time: time,
                    }));
                }
            }
            _ => self.records.push(MutableRecord::Chunk { time, chunk }),
        }
    }

    fn push_text_like(
        &mut self,
        time: i64,
        index: u64,
        text: &str,
        kind: RunKind,
        chunk: &StreamChunk,
    ) {
        let _ = chunk;
        let gap = match self.records.last() {
            Some(MutableRecord::Run(run)) if run.kind == kind && run.index == index => {
                safe_gap(run.last_time, time)
            }
            _ => None,
        };
        if let Some(gap) = gap {
            if let Some(MutableRecord::Run(run)) = self.records.last_mut() {
                run.dt.push(gap);
                run.pieces.push(text.to_owned());
                run.last_time = time;
            }
        } else {
            self.records.push(MutableRecord::Run(Run {
                kind,
                time0: time,
                index,
                dt: Vec::new(),
                pieces: vec![text.to_owned()],
                id: ToolCallId::from(""),
                name: None,
                last_time: time,
            }));
        }
    }

    /// The current compact attempt stream as durable record values.
    pub fn snapshot(&self) -> Vec<AssistantStreamRecord> {
        self.records
            .iter()
            .map(|record| match record {
                MutableRecord::Run(run) => match run.kind {
                    RunKind::Text => AssistantStreamRecord::TextChunks {
                        time0: run.time0,
                        index: run.index,
                        dt: run.dt.clone(),
                        texts: run.pieces.clone(),
                    },
                    RunKind::Reasoning => AssistantStreamRecord::ReasoningChunks {
                        time0: run.time0,
                        index: run.index,
                        dt: run.dt.clone(),
                        texts: run.pieces.clone(),
                    },
                    RunKind::ToolCall => AssistantStreamRecord::ToolCallChunks {
                        time0: run.time0,
                        index: run.index,
                        dt: run.dt.clone(),
                        id: run.id.clone(),
                        name: run.name.clone(),
                        args: run.pieces.clone(),
                    },
                },
                MutableRecord::Chunk { time, chunk } => AssistantStreamRecord::Chunk {
                    time: *time,
                    chunk: chunk.clone(),
                },
            })
            .collect()
    }
}

#[derive(Debug)]
struct PartialBlock {
    block_type: PartialKind,
    text: String,
    tool_call_id: Option<ToolCallId>,
    tool_call_name: Option<String>,
    tool_call_arguments: String,
    /// Set by `block-end` — authoritative, and freezes the partial.
    closed: Option<ContentBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartialKind {
    Text,
    Reasoning,
    ToolCall,
}

/// Incremental chunk-to-message assembler (`BlockAssembler`).
///
/// Tolerant of delta-only protocols; deltas arriving for an index already
/// closed by `block-end` are ignored so a misbehaving adapter cannot grow
/// memory or corrupt a completed block.
#[derive(Debug, Default)]
pub struct BlockAssembler {
    partials: HashMap<u64, PartialBlock>,
    order: Vec<u64>,
    usage: Option<TokenUsage>,
    finish: Option<FinishReason>,
    replay_state: Option<ReplayState>,
}

impl BlockAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one chunk into the assembly state, in stream order.
    pub fn push(&mut self, chunk: &StreamChunk) {
        match chunk {
            StreamChunk::BlockStart { index, block_type } => {
                if !self.partials.contains_key(index) {
                    self.order.push(*index);
                    self.partials.insert(
                        *index,
                        PartialBlock {
                            block_type: kind_of(*block_type),
                            text: String::new(),
                            tool_call_id: None,
                            tool_call_name: None,
                            tool_call_arguments: String::new(),
                            closed: None,
                        },
                    );
                }
            }
            StreamChunk::TextDelta { index, text } => {
                let partial = self.ensure(*index, PartialKind::Text);
                if partial.closed.is_none() {
                    partial.text.push_str(text);
                }
            }
            StreamChunk::ReasoningDelta { index, text } => {
                let partial = self.ensure(*index, PartialKind::Reasoning);
                if partial.closed.is_none() {
                    partial.text.push_str(text);
                }
            }
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let partial = self.ensure(*index, PartialKind::ToolCall);
                if partial.closed.is_none() {
                    partial.tool_call_id = Some(id.clone());
                    if let Some(name) = name.as_ref().filter(|name| !name.is_empty()) {
                        partial.tool_call_name = Some(name.clone());
                    }
                    partial.tool_call_arguments.push_str(arguments_delta);
                }
            }
            StreamChunk::BlockEnd { index, block } => {
                let partial = self.ensure(*index, kind_of_block(block));
                // First close wins; ignoring re-close stragglers keeps streamed
                // output and the final assembled block in agreement.
                if partial.closed.is_none() {
                    partial.closed = Some(block.clone());
                }
            }
            StreamChunk::Usage { usage } => self.usage = Some(usage.clone()),
            StreamChunk::Finish {
                reason,
                replay_state,
            } => {
                self.finish = Some(reason.clone());
                self.replay_state = replay_state.clone();
            }
        }
    }

    fn ensure(&mut self, index: u64, block_type: PartialKind) -> &mut PartialBlock {
        if !self.partials.contains_key(&index) {
            self.order.push(index);
            self.partials.insert(
                index,
                PartialBlock {
                    block_type,
                    text: String::new(),
                    tool_call_id: None,
                    tool_call_name: None,
                    tool_call_arguments: String::new(),
                    closed: None,
                },
            );
        }
        self.partials.get_mut(&index).expect("inserted above")
    }

    fn assemble(partial: &PartialBlock, index: u64) -> ContentBlock {
        if let Some(block) = &partial.closed {
            return block.clone();
        }
        match partial.block_type {
            PartialKind::Text => ContentBlock::Text {
                text: partial.text.clone(),
            },
            PartialKind::Reasoning => ContentBlock::Reasoning {
                text: partial.text.clone(),
            },
            PartialKind::ToolCall => ContentBlock::ToolCall(crate::ToolRequest {
                id: partial
                    .tool_call_id
                    .clone()
                    .unwrap_or_else(|| ToolCallId::from(format!("call-{index}").as_str())),
                name: partial.tool_call_name.clone().unwrap_or_default(),
                arguments: partial.tool_call_arguments.clone(),
            }),
        }
    }

    /// The shared keep/drop decision over all seen blocks: max-token truncation
    /// drops tool calls that cannot be executed safely, and replay metadata is
    /// pruned in step so the two cannot disagree.
    fn assembled(&self) -> (Vec<ContentBlock>, Option<ReplayState>) {
        let all: Vec<ContentBlock> = self
            .order
            .iter()
            .map(|index| Self::assemble(&self.partials[index], *index))
            .collect();
        let kept: Option<Vec<bool>> = if matches!(self.finish_reason(), FinishReason::MaxTokens) {
            Some(
                all.iter()
                    .map(|block| !matches!(block, ContentBlock::ToolCall(_)))
                    .collect(),
            )
        } else {
            None
        };
        let blocks: Vec<ContentBlock> = match &kept {
            None => all.clone(),
            Some(kept) => all
                .iter()
                .zip(kept.iter())
                .filter(|(_, keep)| **keep)
                .map(|(block, _)| block.clone())
                .collect(),
        };
        let Some(envelope) = &self.replay_state else {
            return (blocks, None);
        };
        let Some(entries) = &envelope.blocks else {
            return (blocks, Some(envelope.clone()));
        };
        if entries.len() != all.len() {
            return (blocks, None);
        }
        let replay = match &kept {
            None => Some(envelope.clone()),
            Some(_) if blocks.len() == all.len() => Some(envelope.clone()),
            Some(kept) => Some(ReplayState {
                response: envelope.response.clone(),
                blocks: Some(
                    entries
                        .iter()
                        .zip(kept.iter())
                        .filter(|(_, keep)| **keep)
                        .map(|(entry, _)| entry.clone())
                        .collect(),
                ),
            }),
        };
        (blocks, replay)
    }

    /// All blocks seen so far, in stream order. Max-token truncation drops tool
    /// calls; open blocks assemble from their accumulated deltas.
    pub fn blocks(&self) -> Vec<ContentBlock> {
        self.assembled().0
    }

    /// The prefix an interrupted stream can safely finalize: closed and open
    /// text/reasoning blocks with non-whitespace content, in stream order.
    /// Tool calls are omitted because interruption precedes dispatch; open
    /// unknown blocks are also omitted.
    pub fn interrupted_blocks(&self) -> Vec<ContentBlock> {
        self.order
            .iter()
            .filter_map(|index| {
                let partial = &self.partials[index];
                let is_textual = match &partial.closed {
                    Some(ContentBlock::Text { .. }) | Some(ContentBlock::Reasoning { .. }) => true,
                    Some(_) => false,
                    None => matches!(
                        partial.block_type,
                        PartialKind::Text | PartialKind::Reasoning
                    ),
                };
                if !is_textual {
                    return None;
                }
                let block = Self::assemble(partial, *index);
                match &block {
                    ContentBlock::Text { text } | ContentBlock::Reasoning { text }
                        if !text.trim().is_empty() =>
                    {
                        Some(block)
                    }
                    _ => None,
                }
            })
            .collect()
    }

    /// Usage from the latest `usage` chunk; `None` until one arrives.
    pub fn usage(&self) -> Option<&TokenUsage> {
        self.usage.as_ref()
    }

    /// Finish reason from the `finish` chunk, defaulting to stop when the
    /// stream omitted one.
    pub fn finish_reason(&self) -> FinishReason {
        self.finish.clone().unwrap_or(FinishReason::Stop)
    }

    /// Replay metadata from the terminal finish chunk, with per-block entries
    /// pruned in step with [`BlockAssembler::blocks`]; `None` when the
    /// envelope's entries do not align with the emitted blocks.
    pub fn replay_state(&self) -> Option<ReplayState> {
        self.assembled().1
    }
}

fn kind_of(block_type: BlockType) -> PartialKind {
    match block_type {
        BlockType::Text => PartialKind::Text,
        BlockType::Reasoning => PartialKind::Reasoning,
        BlockType::ToolCall => PartialKind::ToolCall,
    }
}

fn kind_of_block(block: &ContentBlock) -> PartialKind {
    match block {
        ContentBlock::Text { .. } => PartialKind::Text,
        ContentBlock::Reasoning { .. } => PartialKind::Reasoning,
        ContentBlock::ToolCall(_) => PartialKind::ToolCall,
    }
}

/// Folds one model attempt into one compact stream plus ordered transient
/// frames (`AssistantStreamAttempt`).
///
/// The oracle emits through an agent-scoped dispatcher and allocates frame
/// revisions from a per-lifecycle counter; this port takes each allocated
/// revision as a parameter and returns the exact frame for the integration to
/// publish, keeping frame emission free of hidden global state.
pub struct AssistantStreamAttempt {
    accumulator: AssistantStreamAccumulator,
    assembler: BlockAssembler,
    index: u64,
    terminal: bool,
    /// Attempt identity unique within this Agent lifecycle: `{sessionId}:{attempt}`.
    pub attempt_id: AttemptId,
    /// Durable turn owning the request.
    pub turn: u64,
    /// Durable step owning the request.
    pub step: u64,
}

impl AssistantStreamAttempt {
    pub fn new(session_id: &SessionId, attempt: u64, turn: u64, step: u64) -> Self {
        Self {
            accumulator: AssistantStreamAccumulator::default(),
            assembler: BlockAssembler::new(),
            index: 0,
            terminal: false,
            attempt_id: AttemptId(format!("{}:{}", session_id.as_str(), attempt)),
            turn,
            step,
        }
    }

    /// Whether this started attempt has emitted its terminal frame.
    pub fn ended(&self) -> bool {
        self.terminal
    }

    /// The opening marker frame, published before the first delivered chunk.
    /// `revision` is the lifecycle-allocated revision for this frame.
    pub fn start_frame(&self, revision: u64) -> AssistantFrame {
        AssistantFrame::Start {
            attempt_id: self.attempt_id.clone(),
            revision,
            position: crate::StepPosition {
                turn: self.turn,
                step: self.step,
            },
        }
    }

    /// Snapshot one chunk once, feeding durable compaction and assembly, and
    /// produce its live frame. `time` is the chunk's millisecond timestamp
    /// (the oracle reads `Date.now()` at delivery).
    pub fn push(&mut self, chunk: StreamChunk, time: i64, revision: u64) -> AssistantFrame {
        self.accumulator.push(time, chunk.clone());
        self.assembler.push(&chunk);
        let index = self.index;
        self.index += 1;
        AssistantFrame::Chunk {
            attempt_id: self.attempt_id.clone(),
            revision,
            index: index as usize,
            time,
            chunk,
        }
    }

    /// Number of delivered raw stream chunks; terminal frames use this exact index.
    pub fn frame_index(&self) -> usize {
        self.index as usize
    }

    /// The chunk timestamp source the oracle uses (`Date.now()`).
    pub fn now_millis() -> i64 {
        Utc::now().timestamp_millis()
    }

    /// Publish terminal settlement after the matching durable event commits.
    /// When the commit fails the attempt abandons — the caller publishes
    /// [`AssistantStreamAttempt::abandon`] — and the commit error propagates,
    /// exactly as the oracle's settle catch path.
    pub fn settle<E>(
        &mut self,
        event_type: AssistantEventType,
        revision: u64,
        append: impl FnOnce() -> Result<SessionSeq, E>,
    ) -> Result<AssistantFrame, E> {
        let seq = match append() {
            Ok(seq) => seq,
            Err(error) => {
                self.terminal = true;
                return Err(error);
            }
        };
        self.terminal = true;
        Ok(AssistantFrame::End {
            attempt_id: self.attempt_id.clone(),
            revision,
            index: self.index as usize,
            outcome: AssistantSettlement::Committed { event_type, seq },
        })
    }

    /// The abandonment terminal frame, published when no durable attempt event
    /// can be committed.
    pub fn abandon(&mut self, revision: u64) -> AssistantFrame {
        self.terminal = true;
        AssistantFrame::End {
            attempt_id: self.attempt_id.clone(),
            revision,
            index: self.index as usize,
            outcome: AssistantSettlement::Abandoned,
        }
    }

    /// Exact compact stream for the final durable event.
    pub fn stream(&self) -> Vec<AssistantStreamRecord> {
        self.accumulator.snapshot()
    }

    /// Canonical completed-message blocks from the same chunks.
    pub fn blocks(&self) -> Vec<ContentBlock> {
        self.assembler.blocks()
    }

    /// Safe visible prefix when cancellation interrupts the attempt.
    pub fn interrupted_blocks(&self) -> Vec<ContentBlock> {
        self.assembler.interrupted_blocks()
    }

    /// Latest adapter-reported usage in the stream.
    pub fn usage(&self) -> Option<&TokenUsage> {
        self.assembler.usage()
    }

    /// Terminal reason, defaulting to stop when the stream omitted one.
    pub fn finish(&self) -> FinishReason {
        self.assembler.finish_reason()
    }

    /// Replay state carried by the terminal finish record.
    pub fn replay_state(&self) -> Option<ReplayState> {
        self.assembler.replay_state()
    }
}
