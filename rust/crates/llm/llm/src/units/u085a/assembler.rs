//! Incremental chunk-to-message assembler; canonical assembly algorithm.

use std::collections::HashMap;

use super::message::{Message, create_assistant_message};
use super::types::{ContentBlock, FinishReason, ReplayEnvelope, StreamChunk, TokenUsage};

#[derive(Clone, Debug)]
struct PartialBlock {
    block_type: String,
    text: String,
    tool_call_id: Option<String>,
    tool_call_name: Option<String>,
    tool_call_arguments: String,
    block: Option<ContentBlock>,
}

impl PartialBlock {
    fn new(block_type: impl Into<String>) -> Self {
        Self {
            block_type: block_type.into(),
            text: String::new(),
            tool_call_id: None,
            tool_call_name: None,
            tool_call_arguments: String::new(),
            block: None,
        }
    }
}

/// Incrementally assembles raw stream chunks into complete content blocks.
#[derive(Default, Debug)]
pub struct BlockAssembler {
    partials: HashMap<usize, PartialBlock>,
    order: Vec<usize>,
    usage: Option<TokenUsage>,
    finish: Option<FinishReason>,
    replay_state: Option<ReplayEnvelope>,
}

impl BlockAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one chunk into assembly state.
    pub fn push(&mut self, chunk: &StreamChunk) {
        match chunk {
            StreamChunk::BlockStart { index, block_type } => {
                if !self.partials.contains_key(index) {
                    self.order.push(*index);
                    self.partials.insert(*index, PartialBlock::new(block_type));
                }
            }
            StreamChunk::TextDelta { index, text } => {
                let partial = self.ensure(*index, "text");
                if partial.block.is_none() {
                    partial.text.push_str(text)
                }
            }
            StreamChunk::ReasoningDelta { index, text } => {
                let partial = self.ensure(*index, "reasoning");
                if partial.block.is_none() {
                    partial.text.push_str(text)
                }
            }
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let partial = self.ensure(*index, "tool-call");
                if partial.block.is_none() {
                    partial.tool_call_id = Some(id.clone());
                    if let Some(name) = name {
                        partial.tool_call_name = Some(name.clone())
                    }
                    partial.tool_call_arguments.push_str(arguments_delta);
                }
            }
            StreamChunk::BlockEnd { index, block } => {
                let partial = self.ensure(*index, block.block_type());
                if partial.block.is_none() {
                    partial.block = Some(block.clone())
                }
            }
            StreamChunk::Usage { usage } => self.usage = Some(*usage),
            StreamChunk::Finish {
                reason,
                replay_state,
            } => {
                self.finish = Some(reason.clone());
                self.replay_state = replay_state.clone();
            }
        }
    }

    fn ensure(&mut self, index: usize, block_type: &str) -> &mut PartialBlock {
        if !self.partials.contains_key(&index) {
            self.order.push(index);
            self.partials.insert(index, PartialBlock::new(block_type));
        }
        self.partials.get_mut(&index).expect("inserted partial")
    }

    fn assemble_partial(partial: &PartialBlock, index: usize) -> Result<ContentBlock, String> {
        if let Some(block) = &partial.block {
            return Ok(block.clone());
        }
        match partial.block_type.as_str() {
            "text" => Ok(ContentBlock::Text {
                text: partial.text.clone(),
            }),
            "reasoning" => Ok(ContentBlock::Reasoning {
                text: partial.text.clone(),
            }),
            "tool-call" => Ok(ContentBlock::ToolCall {
                id: partial
                    .tool_call_id
                    .clone()
                    .unwrap_or_else(|| format!("call-{index}")),
                name: partial.tool_call_name.clone().unwrap_or_default(),
                arguments: partial.tool_call_arguments.clone(),
            }),
            other => Err(format!(
                "cannot assemble incomplete block of type \"{other}\""
            )),
        }
    }

    fn assembled(&self) -> Result<(Vec<ContentBlock>, Option<ReplayEnvelope>), String> {
        let mut all = Vec::with_capacity(self.order.len());
        for index in &self.order {
            let partial = self.partials.get(index).ok_or_else(|| {
                format!("BlockAssembler invariant violated: no partial for index {index}")
            })?;
            all.push(Self::assemble_partial(partial, *index)?);
        }
        let keep: Option<Vec<bool>> = if self.finish().kind() == "max-tokens" {
            Some(
                all.iter()
                    .map(|block| !matches!(block, ContentBlock::ToolCall { .. }))
                    .collect(),
            )
        } else {
            None
        };
        let blocks = match &keep {
            None => all.clone(),
            Some(kept) => all
                .iter()
                .zip(kept)
                .filter_map(|(block, keep)| keep.then(|| block.clone()))
                .collect::<Vec<_>>(),
        };
        let Some(envelope) = &self.replay_state else {
            return Ok((blocks, None));
        };
        let Some(entries) = &envelope.blocks else {
            return Ok((blocks, Some(envelope.clone())));
        };
        if entries.len() != all.len() {
            return Ok((blocks, None));
        }
        let replay = match &keep {
            None => Some(envelope.clone()),
            Some(kept) if blocks.len() == all.len() => Some(envelope.clone()),
            Some(kept) => Some(ReplayEnvelope {
                response: envelope.response.clone(),
                blocks: Some(
                    entries
                        .iter()
                        .zip(kept)
                        .filter_map(|(entry, keep)| keep.then(|| entry.clone()))
                        .collect(),
                ),
            }),
        };
        Ok((blocks, replay))
    }

    /// Assemble all blocks seen so far, in stream order.
    pub fn blocks(&self) -> Vec<ContentBlock> {
        self.assembled().map(|result| result.0).unwrap_or_default()
    }

    /// Fallible exact assembly, preserving the unknown-open-block error.
    pub fn try_blocks(&self) -> Result<Vec<ContentBlock>, String> {
        self.assembled().map(|result| result.0)
    }

    /// Assemble the prefix an interrupted stream can safely finalize.
    pub fn interrupted_blocks(&self) -> Vec<ContentBlock> {
        let mut blocks = Vec::new();
        for index in &self.order {
            let Some(partial) = self.partials.get(index) else {
                continue;
            };
            let block_type = partial
                .block
                .as_ref()
                .map_or(partial.block_type.as_str(), ContentBlock::block_type);
            if block_type != "text" && block_type != "reasoning" {
                continue;
            }
            if let Ok(block) = Self::assemble_partial(partial, *index) {
                if block.text().is_some_and(|text| !text.trim().is_empty()) {
                    blocks.push(block)
                }
            }
        }
        blocks
    }

    pub fn usage(&self) -> Option<TokenUsage> {
        self.usage
    }
    pub fn finish(&self) -> FinishReason {
        self.finish.clone().unwrap_or_default()
    }
    pub fn replay_state(&self) -> Option<ReplayEnvelope> {
        self.assembled().ok().and_then(|result| result.1)
    }

    /// The assembled assistant message with a fresh stable identity.
    pub fn message(&self, provider: impl Into<String>, model: impl Into<String>) -> Message {
        create_assistant_message(
            self.blocks(),
            provider,
            model,
            self.replay_state()
                .map(|envelope| serde_json::to_value(envelope).unwrap_or(serde_json::Value::Null)),
        )
    }
}
