//! Canonical incremental chunk-to-message assembler.

use std::collections::HashMap;

use super::message::{AssistantProviderMetadata, Message};
use super::types::{ContentBlock, FinishReason, ReplayEnvelope, StreamChunk, TokenUsage, ToolCallId};

#[derive(Debug, Clone)]
struct PartialBlock {
    block_type: String,
    text: String,
    tool_call_id: Option<ToolCallId>,
    tool_call_name: Option<String>,
    tool_call_arguments: String,
    /// Set by block-end; first close wins and freezes the partial.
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

/// Incrementally assembles raw chunks into complete content blocks and a final
/// assistant message. Delta-only protocols are tolerated; deltas for a closed
/// index are ignored so malformed streams cannot corrupt completed blocks.
#[derive(Debug, Default)]
pub struct BlockAssembler {
    partials: HashMap<usize, PartialBlock>,
    order: Vec<usize>,
    usage: Option<TokenUsage>,
    finish: Option<FinishReason>,
    replay_state: Option<ReplayEnvelope>,
}

impl BlockAssembler {
    pub fn new() -> Self { Self::default() }

    pub fn push(&mut self, chunk: StreamChunk) {
        match chunk {
            StreamChunk::BlockStart { index, block_type } => {
                if !self.partials.contains_key(&index) {
                    self.order.push(index);
                    self.partials.insert(index, PartialBlock::new(block_type));
                }
            }
            StreamChunk::TextDelta { index, text } => {
                let partial = self.ensure(index, "text");
                if partial.block.is_none() { partial.text.push_str(&text); }
            }
            StreamChunk::ReasoningDelta { index, text } => {
                let partial = self.ensure(index, "reasoning");
                if partial.block.is_none() { partial.text.push_str(&text); }
            }
            StreamChunk::ToolCallDelta { index, id, name, arguments_delta } => {
                let partial = self.ensure(index, "tool-call");
                if partial.block.is_none() {
                    partial.tool_call_id = Some(id);
                    if name.is_some() { partial.tool_call_name = name; }
                    partial.tool_call_arguments.push_str(&arguments_delta);
                }
            }
            StreamChunk::BlockEnd { index, block } => {
                let kind = block.kind().to_owned();
                let partial = self.ensure(index, kind);
                if partial.block.is_none() { partial.block = Some(block); }
            }
            StreamChunk::Usage { usage } => self.usage = Some(usage),
            StreamChunk::Finish { reason, replay_state } => {
                self.finish = Some(reason);
                self.replay_state = replay_state;
            }
        }
    }

    fn ensure(&mut self, index: usize, block_type: impl Into<String>) -> &mut PartialBlock {
        if !self.partials.contains_key(&index) {
            self.order.push(index);
            self.partials.insert(index, PartialBlock::new(block_type));
        }
        self.partials.get_mut(&index).expect("inserted")
    }

    fn assemble(partial: &PartialBlock, index: usize) -> Result<ContentBlock, String> {
        if let Some(block) = &partial.block { return Ok(block.clone()); }
        match partial.block_type.as_str() {
            "text" => Ok(ContentBlock::Text { text: partial.text.clone() }),
            "reasoning" => Ok(ContentBlock::Reasoning { text: partial.text.clone() }),
            "tool-call" => Ok(ContentBlock::ToolCall {
                id: partial.tool_call_id.clone().unwrap_or_else(|| ToolCallId::trusted(format!("call-{index}"))),
                name: partial.tool_call_name.clone().unwrap_or_default(),
                arguments: partial.tool_call_arguments.clone(),
            }),
            other => Err(format!("cannot assemble incomplete block of type \"{other}\"")),
        }
    }

    /// Shared keep/drop decision: max-token truncation drops tool calls and
    /// prunes replay entries at exactly the same positions.
    fn assembled(&self) -> Result<(Vec<ContentBlock>, Option<ReplayEnvelope>), String> {
        let mut all = Vec::with_capacity(self.order.len());
        for index in &self.order {
            let partial = self.partials.get(index).ok_or_else(|| format!("BlockAssembler invariant violated: no partial for index {index}"))?;
            all.push(Self::assemble(partial, *index)?);
        }
        let kept: Option<Vec<bool>> = (self.finish().kind() == "max-tokens")
            .then(|| all.iter().map(|block| !matches!(block, ContentBlock::ToolCall { .. })).collect());
        let blocks = match &kept {
            None => all.clone(),
            Some(kept) => all.iter().cloned().zip(kept).filter_map(|(block, keep)| (*keep).then_some(block)).collect(),
        };
        let Some(envelope) = &self.replay_state else { return Ok((blocks, None)) };
        let Some(entries) = &envelope.blocks else { return Ok((blocks, Some(envelope.clone()))) };
        if entries.len() != all.len() { return Ok((blocks, None)); }
        let replay = match &kept {
            Some(kept) if blocks.len() != all.len() => Some(ReplayEnvelope {
                response: envelope.response.clone(),
                blocks: Some(entries.iter().cloned().zip(kept).filter_map(|(entry, keep)| (*keep).then_some(entry)).collect()),
            }),
            _ => Some(envelope.clone()),
        };
        Ok((blocks, replay))
    }

    pub fn blocks(&self) -> Result<Vec<ContentBlock>, String> {
        Ok(self.assembled()?.0)
    }

    /// Closed and open non-whitespace text/reasoning blocks safe to finalize after interruption.
    pub fn interrupted_blocks(&self) -> Vec<ContentBlock> {
        self.order
            .iter()
            .filter_map(|index| {
                let partial = self.partials.get(index)?;
                let kind = partial.block.as_ref().map(ContentBlock::kind).unwrap_or(&partial.block_type);
                if kind != "text" && kind != "reasoning" { return None; }
                let block = Self::assemble(partial, *index).ok()?;
                match &block {
                    ContentBlock::Text { text } | ContentBlock::Reasoning { text } if !text.trim().is_empty() => Some(block),
                    _ => None,
                }
            })
            .collect()
    }

    pub fn usage(&self) -> Option<TokenUsage> { self.usage }

    pub fn finish(&self) -> FinishReason {
        self.finish.clone().unwrap_or(FinishReason::Stop)
    }

    pub fn replay_state(&self) -> Option<ReplayEnvelope> {
        self.assembled().ok().and_then(|(_, replay)| replay)
    }

    pub fn message(&self, metadata: AssistantProviderMetadata) -> Result<Message, String> {
        Ok(Message::assistant(self.blocks()?, metadata))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_delta_only_blocks() {
        let mut assembler = BlockAssembler::new();
        assembler.push(StreamChunk::TextDelta { index: 0, text: "hi".into() });
        assert_eq!(assembler.blocks().unwrap(), vec![ContentBlock::Text { text: "hi".into() }]);
    }

    #[test]
    fn interruption_omits_tools_and_whitespace() {
        let mut assembler = BlockAssembler::new();
        assembler.push(StreamChunk::TextDelta { index: 0, text: "  ".into() });
        assembler.push(StreamChunk::ReasoningDelta { index: 1, text: "think".into() });
        assembler.push(StreamChunk::ToolCallDelta { index: 2, id: ToolCallId::trusted("x"), name: None, arguments_delta: "{}".into() });
        assert_eq!(assembler.interrupted_blocks(), vec![ContentBlock::Reasoning { text: "think".into() }]);
    }
}
