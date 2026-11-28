//! Action-card placement and dismiss-only fallback lifecycle.

mod copy;
mod view;
pub use view::{
    Act, ActionCard, Bodies, Body, BodyRegistration, Decision, SettingsRow, folded_preview,
};

pub const FENCE: &str = "action-card";
pub const TAIL_SLOT: &str = "conversation.chat.turnTail";
pub const FENCE_SLOT: &str = "conversation.chat.markdown.fence";
pub const SETTINGS_NAMESPACE: &str = "action-cards";

pub struct Proposal<T> {
    pub id: String,
    pub turn: u64,
    pub action: String,
    pub title: String,
    pub brief: String,
    pub details: T,
}

pub fn visible<T>(
    proposals: &[Proposal<T>],
    turn: u64,
    ended: bool,
    closing_answer: bool,
) -> Option<&Proposal<T>> {
    if !ended || !closing_answer {
        return None;
    }
    proposals
        .iter()
        .filter(|proposal| proposal.turn == turn)
        .min_by(|a, b| a.id.cmp(&b.id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Accepted,
    Refused,
    Unconfirmed,
    TransportLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Unavailable,
    Transport,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Dismiss {
    pub card: String,
    generation: u64,
}

impl Dismiss {
    pub const VERB: &str = "dismiss";
}

#[derive(Default)]
pub struct Fallback {
    generation: u64,
    card: Option<String>,
    pending: bool,
    decision_present: bool,
    notice: Option<Notice>,
}

impl Fallback {
    pub fn project(&mut self, card: Option<&str>, decision_present: bool) {
        if self.card.as_deref() != card {
            self.card = card.map(str::to_owned);
            self.pending = false;
            self.notice = None;
        }
        self.decision_present = decision_present;
    }

    pub fn can_dismiss(&self) -> bool {
        self.card.is_some() && !self.decision_present && !self.pending
    }

    pub fn notice(&self) -> Option<Notice> {
        self.notice
    }

    pub fn begin(&mut self) -> Option<Dismiss> {
        if !self.can_dismiss() {
            return None;
        }
        self.pending = true;
        self.notice = None;
        self.generation += 1;
        Some(Dismiss {
            card: self.card.clone()?,
            generation: self.generation,
        })
    }

    pub fn settle(&mut self, request: Dismiss, reply: Reply) -> bool {
        if !self.pending
            || self.generation != request.generation
            || self.card.as_ref() != Some(&request.card)
        {
            return false;
        }
        self.pending = false;
        self.notice = match reply {
            Reply::Accepted => None,
            Reply::Refused | Reply::Unconfirmed => Some(Notice::Unavailable),
            Reply::TransportLost => Some(Notice::Transport),
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_require_a_completed_answer_and_use_the_lowest_id() {
        let proposals = ["b", "a"].map(|id| Proposal {
            id: id.into(),
            turn: 2,
            action: "test".into(),
            title: id.into(),
            brief: String::new(),
            details: (),
        });
        assert!(visible(&proposals, 2, false, true).is_none());
        assert!(visible(&proposals, 2, true, false).is_none());
        assert_eq!(visible(&proposals, 2, true, true).unwrap().id, "a");
    }

    #[test]
    fn a_lost_reply_is_not_a_decision_and_an_old_card_cannot_change_its_replacement() {
        let mut fallback = Fallback::default();
        fallback.project(Some("a"), false);
        let first = fallback.begin().unwrap();
        assert!(fallback.begin().is_none());
        assert!(fallback.settle(first, Reply::TransportLost));
        assert_eq!(fallback.notice(), Some(Notice::Transport));
        let second = fallback.begin().unwrap();
        fallback.project(Some("b"), false);
        assert!(!fallback.settle(second, Reply::Refused));
        assert_eq!(fallback.notice(), None);
        fallback.project(Some("b"), true);
        assert!(!fallback.can_dismiss());
    }
}
