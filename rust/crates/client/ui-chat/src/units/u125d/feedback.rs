//! Chat feedback entry-point adapter.
//!
//! The durable compare-and-set object layer and dialog live in
//! `dsh-client-ui-message-feedback`. This module places that feature's exact
//! GPUI controls at the Chat assistant-action entry point without moving
//! business rules into Chat.

use std::rc::Rc;

use dsh_client_ui_message_feedback::units::u125c::view::message_feedback_actions;
use dsh_client_ui_message_feedback::units::u125c::{
    FeedbackCopy, MessageFeedbackRating, copy_for_locale,
};
use dsh_ui_prelude::Locale;
use dsh_ui_prelude::gpui::{AnyElement, App, Window};

use crate::units::u115a::model::TurnTailChatData;
use crate::units::u116b::controls::RowCallback;

/// Reactive feedback state for one assistant message row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatFeedbackModel {
    pub rating: Option<MessageFeedbackRating>,
    pub pending: bool,
    pub failure: Option<String>,
    pub load_failed: bool,
}

pub type FeedbackRatingCallback = Rc<dyn Fn(MessageFeedbackRating, &mut Window, &mut App)>;

/// Actions bound by the session integration for one row. `choose` either
/// retracts a matching recorded rating or opens the dialog for a new rating;
/// `seed` starts the lazy list read when a control first becomes visible/hovered.
#[derive(Clone)]
pub struct ChatFeedbackEntry {
    pub model: ChatFeedbackModel,
    pub choose: FeedbackRatingCallback,
    pub seed: RowCallback,
}

/// Render the Like/Dislike entry exactly as the message-feedback feature does.
pub fn render_chat_feedback_entry(
    entry: &ChatFeedbackEntry,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let copy: FeedbackCopy = copy_for_locale(locale);
    message_feedback_actions(
        entry.model.rating,
        entry.model.pending,
        entry.model.failure.clone(),
        entry.model.load_failed,
        copy,
        entry.choose.clone(),
        entry.seed.clone(),
        cx,
    )
}

/// Durable assistant message id targeted by a Turn tail, when the finalized
/// message exists. Interrupted partials intentionally have no feedback target.
pub fn feedback_target_message_id(data: &TurnTailChatData) -> Option<&str> {
    data.closing
        .as_ref()?
        .final_node
        .as_ref()?
        .message_id
        .as_deref()
}

/// Whether a Turn tail may expose feedback controls.
pub fn feedback_entry_available(data: &TurnTailChatData) -> bool {
    feedback_target_message_id(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{AssistantChatData, AssistantMessageNode, AssistantStatus};

    #[test]
    fn feedback_target_requires_final_durable_message_id() {
        let data = TurnTailChatData {
            turn: 1,
            seq: 1,
            time: 1,
            closing: Some(AssistantChatData {
                status: AssistantStatus::Settled,
                turn: 1,
                step: 0,
                blocks: Vec::new(),
                time: 1,
                usage: None,
                final_node: Some(AssistantMessageNode {
                    seq: 1,
                    message_id: Some("m".into()),
                    time: 1,
                    turn: 1,
                    step: 0,
                    blocks: Vec::new(),
                    usage: None,
                    provider_metadata: None,
                    request_config: None,
                    timing: None,
                    interrupted: false,
                }),
            }),
            branch_unavailable: false,
            token_usage: None,
        };
        assert_eq!(feedback_target_message_id(&data), Some("m"));
    }
}
