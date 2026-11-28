use std::sync::Arc;

use dsh_prelude::async_trait;

use super::controller::{MessageFeedbackController, MessageFeedbackRemote, describe};
use super::dialog::{FeedbackDialogController, FeedbackDialogTarget, FeedbackSubmit};
use super::types::{FeedbackRecord, MessageFeedbackActionResult, MessageFeedbackError, SessionId};

/// Narrow Session-feedback remote facade.
#[async_trait]
pub trait SessionFeedbackRemote: Send + Sync {
    async fn record(
        &self,
        session_id: &SessionId,
        entry: FeedbackRecord,
    ) -> MessageFeedbackActionResult;
}

struct Router<R, S> {
    feedback: MessageFeedbackController<R>,
    session_remote: Arc<S>,
    session_id: SessionId,
}

#[async_trait]
impl<R: MessageFeedbackRemote, S: SessionFeedbackRemote> FeedbackSubmit for Router<R, S> {
    async fn submit(
        &self,
        target: FeedbackDialogTarget,
        entry: FeedbackRecord,
    ) -> MessageFeedbackActionResult {
        match target {
            FeedbackDialogTarget::Message { message_id, rating } => {
                self.feedback.rate(&message_id, rating, entry).await
            }
            FeedbackDialogTarget::Session => {
                match self.session_remote.record(&self.session_id, entry).await {
                    Ok(()) => Ok(()),
                    Err(mut error) => {
                        error.message = describe(&error.code);
                        Err(error)
                    }
                }
            }
        }
    }
}

/// The per-session pair behind every entry of one session.
pub struct FeedbackSurface<R, S> {
    _session_remote: std::marker::PhantomData<fn() -> S>,
    /// Message-feedback object layer shared by every message control.
    pub feedback: MessageFeedbackController<R>,
    /// Dialog/toast state shared by overlay and message controls.
    pub dialog: FeedbackDialogController,
}

impl<R: MessageFeedbackRemote + 'static, S: SessionFeedbackRemote + 'static> FeedbackSurface<R, S> {
    pub fn new(remote: Arc<R>, session_remote: Arc<S>, session_id: impl Into<SessionId>) -> Self {
        let session_id = session_id.into();
        let feedback = MessageFeedbackController::new(remote, session_id.clone());
        let router = Router {
            feedback: feedback.clone(),
            session_remote,
            session_id,
        };
        Self {
            _session_remote: std::marker::PhantomData,
            feedback,
            dialog: FeedbackDialogController::new(Arc::new(router)),
        }
    }

    /// Reconnect invalidates only what was already read; cold sessions stay cold.
    pub async fn connection_reset(&self) {
        if self.feedback.snapshot().status != super::controller::MessageFeedbackStatus::Cold {
            let _ = self.feedback.resync().await;
        }
    }

    pub fn dispose(&self) {
        self.feedback.dispose();
        self.dialog.dispose();
    }
}

impl From<MessageFeedbackError> for String {
    fn from(value: MessageFeedbackError) -> Self {
        value.message
    }
}
