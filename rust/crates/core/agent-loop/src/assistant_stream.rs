use crate::{
    AssistantEventType, AssistantFrame, AssistantSettlement, ContentBlock, FinishReason,
    ModelRoute, ReplayState, StepPosition, StreamChunk, TokenUsage, TurnError, TurnEvent,
    TurnSession, driver::commit, lifecycle::Progress, units::u029a::AssistantStreamAttempt,
};
use dsh_core::SessionId;

pub(crate) struct Attempt {
    inner: AssistantStreamAttempt,
    position: StepPosition,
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
        let inner = AssistantStreamAttempt::new(
            session_id,
            progress.attempts,
            position.turn,
            position.step,
        );
        session.publish_assistant_frame(inner.start_frame(progress.revision));
        Self { inner, position }
    }

    pub fn push(&mut self, chunk: StreamChunk, session: &dyn TurnSession, progress: &mut Progress) {
        progress.revision += 1;
        let frame = self.inner.push(
            chunk,
            AssistantStreamAttempt::now_millis(),
            progress.revision,
        );
        session.publish_assistant_frame(frame);
    }

    pub fn finish(&self) -> FinishReason {
        self.inner.finish()
    }

    pub fn content(&self, interrupted: bool) -> Option<AssistantContent> {
        let blocks = if interrupted {
            self.inner.interrupted_blocks()
        } else {
            self.inner.blocks()
        };
        if interrupted && blocks.is_empty() {
            return None;
        }
        Some(AssistantContent {
            blocks,
            replay: self.inner.replay_state(),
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
        let index = self.inner.frame_index();
        let stream = self.inner.stream();
        let attempt_id = self.inner.attempt_id.clone();
        let usage: Option<TokenUsage> = self.inner.usage().cloned();
        let (event, event_type) = match content {
            Some(content) => (
                TurnEvent::AssistantMessage(crate::AssistantMessage {
                    position: self.position,
                    route,
                    blocks: content.blocks,
                    interrupted: content.interrupted,
                    usage,
                    replay_state: content.replay,
                    stream,
                }),
                AssistantEventType::Message,
            ),
            None => (
                TurnEvent::AssistantAttempt {
                    position: self.position,
                    stream,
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
            attempt_id,
            revision: progress.revision,
            index,
            outcome,
        });
        committed.map(|_| ())
    }
}
