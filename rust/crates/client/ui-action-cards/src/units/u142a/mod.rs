//! Action-card placement, shared frame behavior, body registration, and settings state.
//!
//! The module keeps the wire/projection vocabulary and interaction state machines
//! independent of GPUI. `view` is the native render adapter; integration code owns
//! Session projection, remote dispatch, slot mounting, and focus/overlay routing.

mod copy;
mod registry;
mod view;

pub use copy::{ActionCardKey, entries, lookup};
pub use registry::{
    Act, ActFuture, Bodies, Body, BodyDescriptor, BodyFrame, BodyMap, BodyRegistration,
    DuplicateBody, Folded, FoldedTextProps, RegisteredBody, SessionAct, Subscription,
};
pub use view::{ActionCard, FoldedText, SettingsRow, folded_preview};

use std::{borrow::Borrow, collections::BTreeMap, fmt, future::Future, pin::Pin, rc::Rc};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

pub const FENCE: &str = "action-card";
pub const TAIL_SLOT: &str = "conversation.chat.turnTail";
pub const FENCE_SLOT: &str = "conversation.chat.markdown.fence";
pub const SETTINGS_SLOT: &str = "settings.general.item";
pub const SETTINGS_NAMESPACE: &str = "action-cards";
pub const LOCALE_NAMESPACE: &str = "actionCards";
pub const TAIL_CONTRIBUTION_ID: &str = "@deepseek-ai/dsh-client-ui-action-cards";
pub const FENCE_CONTRIBUTION_ID: &str = "@deepseek-ai/dsh-client-ui-action-cards/block";
pub const SETTINGS_CONTRIBUTION_ID: &str = "action-cards";
pub const SETTINGS_CONTRIBUTION_ORDER: i32 = 40;

/// Static slot registration facts from `mount.ts`. Dynamic registration/disposal is
/// owned by the native composition adapter, but these values are part of the plugin contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contribution {
    pub slot: &'static str,
    pub id: &'static str,
    pub key: Option<&'static str>,
    pub order: i32,
    pub locale: Option<&'static str>,
}

pub const CONTRIBUTIONS: [Contribution; 3] = [
    Contribution {
        slot: TAIL_SLOT,
        id: TAIL_CONTRIBUTION_ID,
        key: None,
        order: 0,
        locale: Some(LOCALE_NAMESPACE),
    },
    Contribution {
        slot: FENCE_SLOT,
        id: FENCE_CONTRIBUTION_ID,
        key: Some(FENCE),
        order: 0,
        locale: None,
    },
    Contribution {
        slot: SETTINGS_SLOT,
        id: SETTINGS_CONTRIBUTION_ID,
        key: None,
        order: SETTINGS_CONTRIBUTION_ORDER,
        locale: Some(LOCALE_NAMESPACE),
    },
];

/// The root Host entry is deliberately browserless and stateless.
pub fn host_apply() {}

/// The Markdown fence contribution renders nothing wherever it is mounted.
pub fn hidden_card_block() -> Option<()> {
    None
}

/// Kind-defined JSON fields of a proposal, decision, or action payload.
pub type ActionCardFields = Map<String, Value>;

/// Id of one card in its Session. It is opaque outside this plugin family and
/// serializes exactly as the wire string.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(transparent)]
pub struct ActionCardId(String);

impl ActionCardId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for ActionCardId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for ActionCardId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl AsRef<str> for ActionCardId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for ActionCardId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ActionCardId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One card admitted from an `action-card` answer block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ActionCardProposal {
    #[serde(rename = "cardId")]
    pub card_id: ActionCardId,
    pub turn: u64,
    pub action: String,
    pub title: String,
    pub brief: String,
    pub details: ActionCardFields,
}

/// Latest recorded decision of one card. Kind-owned phases share the same object shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ActionCardDecision {
    #[serde(rename = "cardId")]
    pub card_id: ActionCardId,
    pub action: String,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ActionCardFields>,
}

/// Native-body convenience name for the complete recorded decision object.
pub type Decision = ActionCardDecision;

/// Open-Session proposals and decisions by card id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ActionCardView {
    pub proposals: BTreeMap<String, ActionCardProposal>,
    pub decisions: BTreeMap<String, ActionCardDecision>,
}

/// Host `action-cards` configuration object edited by the General settings row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CardSettings {
    pub enabled: bool,
}

/// Result of a user action over the Host wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum ActionCardResult {
    Accepted,
    Settled { decision: ActionCardDecision },
    Refused { reason: String },
    Unconfirmed { reason: String },
}

/// Typed proposal shape used by native bodies after their kind validates `details`.
pub struct Proposal<T> {
    pub card_id: ActionCardId,
    pub turn: u64,
    pub action: String,
    pub title: String,
    pub brief: String,
    pub details: T,
}

/// Select the at-most-one card admitted for a turn; the lowest card id wins.
pub fn proposal_of(view: Option<&ActionCardView>, turn: u64) -> Option<&ActionCardProposal> {
    view?
        .proposals
        .values()
        .filter(|proposal| proposal.turn == turn)
        .min_by(|a, b| a.card_id.cmp(&b.card_id))
}

/// Own-key lookup mirrors `Object.hasOwn`: absent and malformed inherited values are no decision.
pub fn decision_of<'a>(
    view: Option<&'a ActionCardView>,
    card_id: &str,
) -> Option<&'a ActionCardDecision> {
    view?.decisions.get(card_id)
}

/// The tail admits a card only after its turn has ended with closing answer text.
pub fn visible_wire<'a>(
    view: Option<&'a ActionCardView>,
    turn: u64,
    ended: bool,
    closing_answer: bool,
) -> Option<&'a ActionCardProposal> {
    if !ended || !closing_answer {
        return None;
    }
    proposal_of(view, turn)
}

/// Complete data selected by the turn-tail contribution: the admitted proposal and
/// its own latest decision (or absence), ready for the shared frame.
pub fn action_card_tail<'a>(
    view: Option<&'a ActionCardView>,
    turn: u64,
    ended: bool,
    closing_answer: bool,
) -> Option<(&'a ActionCardProposal, Option<&'a ActionCardDecision>)> {
    let proposal = visible_wire(view, turn, ended, closing_answer)?;
    Some((proposal, decision_of(view, proposal.card_id.as_str())))
}

/// Typed-body form of the same turn admission rule.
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
        .min_by(|a, b| a.card_id.cmp(&b.card_id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Accepted,
    Settled,
    Refused,
    Unconfirmed,
    TransportLost,
}

/// Map the Session-bound Host result to the fallback lifecycle. The browser adapter
/// collapses both a transport rejection and an unsuccessful remote envelope to `None`;
/// both mean the outcome could not be confirmed rather than a Host refusal.
pub fn fallback_reply(result: Option<&ActionCardResult>) -> Reply {
    match result {
        None => Reply::TransportLost,
        Some(ActionCardResult::Accepted) => Reply::Accepted,
        Some(ActionCardResult::Settled { .. }) => Reply::Settled,
        Some(ActionCardResult::Refused { .. }) => Reply::Refused,
        Some(ActionCardResult::Unconfirmed { .. }) => Reply::Unconfirmed,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Unavailable,
    Transport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dismiss {
    pub card: ActionCardId,
    generation: u64,
}

impl Dismiss {
    pub const VERB: &str = "dismiss";

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// Fallback dismiss lifecycle. A reply settles only the generation/card pair that
/// began it, so a stale response cannot mutate the replacement card's state.
#[derive(Default)]
pub struct Fallback {
    generation: u64,
    card: Option<ActionCardId>,
    pending: bool,
    decision_present: bool,
    notice: Option<Notice>,
}

impl Fallback {
    pub fn project(&mut self, card: Option<&ActionCardId>, decision_present: bool) {
        if self.card != card.cloned() {
            self.card = card.cloned();
            self.pending = false;
            self.notice = None;
        }
        self.decision_present = decision_present;
    }

    pub fn can_dismiss(&self) -> bool {
        self.card.is_some() && !self.decision_present && !self.pending
    }

    pub fn pending(&self) -> bool {
        self.pending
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
            Reply::Accepted | Reply::Settled => None,
            Reply::Refused | Reply::Unconfirmed => Some(Notice::Unavailable),
            Reply::TransportLost => Some(Notice::Transport),
        };
        true
    }
}

/// Host configuration form readiness used by the General settings row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsStatus {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsReply {
    Accepted,
    Refused,
    TransportLost,
}

/// Promise-like settings writer injected by the composition owner. `Ok` is the
/// ConfigForm acceptance boolean; `Err` is any rejected/lost transport.
pub type SettingsWriteFuture = Pin<Box<dyn Future<Output = Result<bool, ()>>>>;
pub type SettingsWriter = Rc<dyn Fn(bool) -> SettingsWriteFuture>;

/// Collapse the settings writer promise at the integration boundary: `Some` is its
/// boolean acceptance value, while `None` is a rejected/lost transport.
pub fn settings_reply(accepted: Option<bool>) -> SettingsReply {
    match accepted {
        Some(true) => SettingsReply::Accepted,
        Some(false) => SettingsReply::Refused,
        None => SettingsReply::TransportLost,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsWrite {
    pub enabled: bool,
    generation: u64,
}

impl SettingsWrite {
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// Platform-neutral controlled-switch write state. The accepted value never changes
/// locally: only a later Host projection can move the switch, exactly as in the React row.
#[derive(Default)]
pub struct SettingsForm {
    enabled: bool,
    status: SettingsStatus,
    writable: bool,
    busy: bool,
    failed: bool,
    generation: u64,
}

impl SettingsForm {
    pub fn project(&mut self, enabled: Option<bool>, status: SettingsStatus, writable: bool) {
        self.enabled = enabled == Some(true);
        self.status = status;
        self.writable = writable;
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn can_write(&self) -> bool {
        !self.busy && self.status == SettingsStatus::Ready && self.writable
    }

    pub fn begin(&mut self, enabled: bool) -> Option<SettingsWrite> {
        if !self.can_write() {
            return None;
        }
        self.failed = false;
        self.busy = true;
        self.generation += 1;
        Some(SettingsWrite {
            enabled,
            generation: self.generation,
        })
    }

    pub fn settle(&mut self, write: SettingsWrite, reply: SettingsReply) -> bool {
        if !self.busy || write.generation != self.generation {
            return false;
        }
        self.busy = false;
        self.failed = reply != SettingsReply::Accepted;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn proposal(id: &str, turn: u64) -> ActionCardProposal {
        ActionCardProposal {
            card_id: id.into(),
            turn,
            action: "test_action".into(),
            title: id.into(),
            brief: String::new(),
            details: Map::new(),
        }
    }

    #[test]
    fn cards_require_a_completed_answer_and_use_the_lowest_id() {
        let proposals = ["b", "a"].map(|id| Proposal {
            card_id: id.into(),
            turn: 2,
            action: "test".into(),
            title: id.into(),
            brief: String::new(),
            details: (),
        });
        assert!(visible(&proposals, 2, false, true).is_none());
        assert!(visible(&proposals, 2, true, false).is_none());
        assert_eq!(
            visible(&proposals, 2, true, true).unwrap().card_id.as_str(),
            "a"
        );

        let mut view = ActionCardView::default();
        view.proposals.insert("b".into(), proposal("b", 2));
        view.proposals.insert("a".into(), proposal("a", 2));
        view.proposals
            .insert("earlier".into(), proposal("earlier", 1));
        assert_eq!(proposal_of(Some(&view), 2).unwrap().card_id.as_str(), "a");
        assert!(visible_wire(Some(&view), 2, true, false).is_none());
        let (tail, decision) = action_card_tail(Some(&view), 2, true, true).unwrap();
        assert_eq!(tail.card_id.as_str(), "a");
        assert!(decision.is_none());
    }

    #[test]
    fn decision_lookup_uses_only_own_keys_and_result_wire_tags_are_exact() {
        let mut view = ActionCardView::default();
        view.proposals
            .insert("toString".into(), proposal("toString", 3));
        assert!(decision_of(Some(&view), "toString").is_none());
        let decision = ActionCardDecision {
            card_id: "toString".into(),
            action: "test_action".into(),
            phase: "dismissed".into(),
            data: None,
        };
        view.decisions.insert("toString".into(), decision.clone());
        assert_eq!(decision_of(Some(&view), "toString"), Some(&decision));

        let wire =
            dsh_prelude::serde_json::to_value(ActionCardResult::Settled { decision }).unwrap();
        assert_eq!(wire["status"], json!("settled"));
        assert_eq!(wire["decision"]["cardId"], json!("toString"));
        assert!(wire["decision"].get("data").is_none());
    }

    #[test]
    fn a_lost_reply_is_not_a_decision_and_an_old_card_cannot_change_its_replacement() {
        let mut fallback = Fallback::default();
        fallback.project(Some(&"a".into()), false);
        let first = fallback.begin().unwrap();
        assert!(fallback.begin().is_none());
        assert!(fallback.settle(first, Reply::TransportLost));
        assert_eq!(fallback.notice(), Some(Notice::Transport));
        let second = fallback.begin().unwrap();
        fallback.project(Some(&"b".into()), false);
        assert!(!fallback.settle(second, Reply::Refused));
        assert_eq!(fallback.notice(), None);
        fallback.project(Some(&"b".into()), true);
        assert!(!fallback.can_dismiss());
    }

    #[test]
    fn integration_result_mapping_and_static_contributions_are_exact() {
        assert_eq!(fallback_reply(None), Reply::TransportLost);
        assert_eq!(
            fallback_reply(Some(&ActionCardResult::Accepted)),
            Reply::Accepted
        );
        assert_eq!(
            fallback_reply(Some(&ActionCardResult::Refused {
                reason: "busy".into()
            })),
            Reply::Refused
        );
        assert_eq!(settings_reply(Some(true)), SettingsReply::Accepted);
        assert_eq!(settings_reply(Some(false)), SettingsReply::Refused);
        assert_eq!(settings_reply(None), SettingsReply::TransportLost);

        assert_eq!(CONTRIBUTIONS.len(), 3);
        assert_eq!(CONTRIBUTIONS[0].slot, "conversation.chat.turnTail");
        assert_eq!(CONTRIBUTIONS[0].locale, Some("actionCards"));
        assert_eq!(CONTRIBUTIONS[1].key, Some("action-card"));
        assert_eq!(CONTRIBUTIONS[2].order, 40);
    }

    #[test]
    fn settings_writes_are_controlled_busy_once_and_report_refusal_or_transport() {
        let mut form = SettingsForm::default();
        assert!(form.begin(true).is_none());
        form.project(Some(true), SettingsStatus::Ready, true);
        let write = form.begin(false).unwrap();
        assert!(form.busy());
        assert!(form.begin(true).is_none());
        assert!(!form.failed());
        let stale = SettingsWrite {
            enabled: true,
            generation: write.generation() + 1,
        };
        assert!(!form.settle(stale, SettingsReply::Refused));
        assert!(form.busy());
        assert!(form.settle(write, SettingsReply::Refused));
        assert!(!form.busy());
        assert!(form.failed());
        assert!(form.enabled());

        let write = form.begin(false).unwrap();
        assert!(form.settle(write, SettingsReply::Accepted));
        assert!(!form.failed());
        form.project(Some(false), SettingsStatus::Ready, true);
        assert!(!form.enabled());
    }
}
