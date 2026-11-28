use crate::{
    AssistantEventType, AssistantFrame, AssistantMessage, AssistantSettlement, AttemptId,
    BlockType, ContentBlock, FinishReason, ModelRoute, ReplayState, StepPosition, StreamChunk,
    TimedChunk, TokenUsage, ToolRequest, TurnError, TurnEvent, TurnSession, driver::commit,
    lifecycle::Progress,
};
use dsh_core::{SessionId, ToolCallId};
use dsh_prelude::chrono::Utc;
use std::collections::HashMap;

pub(crate) struct Attempt {
    id: AttemptId,
    position: StepPosition,
    stream: Vec<TimedChunk>,
    indexes: HashMap<u64, usize>,
    blocks: Vec<PartialBlock>,
    finish: FinishReason,
    usage: Option<TokenUsage>,
    replay: Option<ReplayState>,
}

pub(crate) struct AssistantContent {
    pub blocks: Vec<ContentBlock>,
    pub replay: Option<ReplayState>,
    pub interrupted: bool,
}

impl Attempt {
    pub fn start(
        session_id: &SessionId,
        position: StepPosition,
        session: &dyn TurnSession,
        progress: &mut Progress,
    ) -> Self {
        progress.attempts += 1;
        progress.revision += 1;
        let id = AttemptId(format!("{}:{}", session_id.as_str(), progress.attempts));
        session.publish_assistant_frame(AssistantFrame::Start {
            attempt_id: id.clone(),
            revision: progress.revision,
            position,
        });
        Self {
            id,
            position,
            stream: Vec::new(),
            indexes: HashMap::new(),
            blocks: Vec::new(),
            finish: FinishReason::Stop,
            usage: None,
            replay: None,
        }
    }

    pub fn push(&mut self, chunk: StreamChunk, session: &dyn TurnSession, progress: &mut Progress) {
        match &chunk {
            StreamChunk::BlockStart { index, block_type } => {
                self.block(*index, *block_type);
            }
            StreamChunk::TextDelta { index, text } => {
                let block = self.block(*index, BlockType::Text);
                if block.closed.is_none() {
                    block.text.push_str(text);
                }
            }
            StreamChunk::ReasoningDelta { index, text } => {
                let block = self.block(*index, BlockType::Reasoning);
                if block.closed.is_none() {
                    block.text.push_str(text);
                }
            }
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let block = self.block(*index, BlockType::ToolCall);
                if block.closed.is_none() {
                    block.call_id = Some(id.clone());
                    if let Some(name) = name.as_ref().filter(|name| !name.is_empty()) {
                        block.call_name.clone_from(name);
                    }
                    block.arguments.push_str(arguments_delta);
                }
            }
            StreamChunk::BlockEnd { index, block } => {
                let kind = match block {
                    ContentBlock::Text { .. } => BlockType::Text,
                    ContentBlock::Reasoning { .. } => BlockType::Reasoning,
                    ContentBlock::ToolCall(_) => BlockType::ToolCall,
                };
                self.block(*index, kind)
                    .closed
                    .get_or_insert_with(|| block.clone());
            }
            StreamChunk::Usage { usage } => self.usage = Some(usage.clone()),
            StreamChunk::Finish {
                reason,
                replay_state,
            } => {
                self.finish = reason.clone();
                self.replay.clone_from(replay_state);
            }
        }
        let time = Utc::now().timestamp_millis();
        let index = self.stream.len();
        self.stream.push(TimedChunk {
            time,
            chunk: chunk.clone(),
        });
        progress.revision += 1;
        session.publish_assistant_frame(AssistantFrame::Chunk {
            attempt_id: self.id.clone(),
            revision: progress.revision,
            index,
            time,
            chunk,
        });
    }

    fn block(&mut self, index: u64, kind: BlockType) -> &mut PartialBlock {
        let slot = *self.indexes.entry(index).or_insert_with(|| {
            let slot = self.blocks.len();
            self.blocks.push(PartialBlock {
                index,
                kind,
                text: String::new(),
                call_id: None,
                call_name: String::new(),
                arguments: String::new(),
                closed: None,
            });
            slot
        });
        &mut self.blocks[slot]
    }

    pub fn finish(&self) -> &FinishReason {
        &self.finish
    }

    pub fn content(&self, interrupted: bool) -> Option<AssistantContent> {
        let keep = |block: &ContentBlock| match block {
            ContentBlock::Text { text } | ContentBlock::Reasoning { text } => {
                !interrupted || !text.trim().is_empty()
            }
            ContentBlock::ToolCall(_) => !interrupted && self.finish != FinishReason::MaxTokens,
        };
        let mut blocks = Vec::new();
        let mut kept = Vec::new();
        for (index, block) in self.blocks.iter().enumerate() {
            let block = block.assemble();
            if keep(&block) {
                blocks.push(block);
                kept.push(index);
            }
        }
        if interrupted && blocks.is_empty() {
            return None;
        }
        let replay = self
            .replay
            .as_ref()
            .and_then(|replay| match &replay.blocks {
                Some(metadata) if metadata.len() != self.blocks.len() => None,
                Some(metadata) => Some(ReplayState {
                    response: replay.response.clone(),
                    blocks: Some(
                        kept.into_iter()
                            .map(|index| metadata[index].clone())
                            .collect(),
                    ),
                }),
                None => Some(replay.clone()),
            });
        Some(AssistantContent {
            blocks,
            replay,
            interrupted,
        })
    }

    pub async fn settle(
        self,
        session: &dyn TurnSession,
        progress: &mut Progress,
        route: ModelRoute,
        content: Option<AssistantContent>,
    ) -> Result<(), TurnError> {
        let index = self.stream.len();
        let (event, event_type) = match content {
            Some(content) => (
                TurnEvent::AssistantMessage(AssistantMessage {
                    position: self.position,
                    route,
                    blocks: content.blocks,
                    interrupted: content.interrupted,
                    usage: self.usage,
                    replay_state: content.replay,
                    stream: self.stream,
                }),
                AssistantEventType::Message,
            ),
            None => (
                TurnEvent::AssistantAttempt {
                    position: self.position,
                    stream: self.stream,
                },
                AssistantEventType::Attempt,
            ),
        };
        let committed = commit(session, event).await;
        let outcome = match &committed {
            Ok(seq) => AssistantSettlement::Committed {
                event_type,
                seq: *seq,
            },
            Err(_) => AssistantSettlement::Abandoned,
        };
        progress.revision += 1;
        session.publish_assistant_frame(AssistantFrame::End {
            attempt_id: self.id,
            revision: progress.revision,
            index,
            outcome,
        });
        committed.map(|_| ())
    }
}

struct PartialBlock {
    index: u64,
    kind: BlockType,
    text: String,
    call_id: Option<ToolCallId>,
    call_name: String,
    arguments: String,
    closed: Option<ContentBlock>,
}

impl PartialBlock {
    fn assemble(&self) -> ContentBlock {
        if let Some(block) = &self.closed {
            return block.clone();
        }
        match self.kind {
            BlockType::Text => ContentBlock::Text {
                text: self.text.clone(),
            },
            BlockType::Reasoning => ContentBlock::Reasoning {
                text: self.text.clone(),
            },
            BlockType::ToolCall => ContentBlock::ToolCall(ToolRequest {
                id: self
                    .call_id
                    .clone()
                    .unwrap_or_else(|| format!("call-{}", self.index).into()),
                name: self.call_name.clone(),
                arguments: self.arguments.clone(),
            }),
        }
    }
}
