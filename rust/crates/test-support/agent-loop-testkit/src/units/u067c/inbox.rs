//! Mutable in-memory Inbox stubs for structural Agent tests.
//!
//! Ported from `packages/test-support/agent-loop-testkit/src/inbox.ts`. The
//! stub exercises only the public queue operations; durable events, projection
//! validation, and live Inbox notifications require a production Agent.

use dsh_llm_llm::units::u085a::Message;
use dsh_prelude::serde::{Deserialize, Serialize};

/// Error thrown by every mutation of an unsupported Inbox placeholder.
pub const UNSUPPORTED_INBOX_MUTATION_ERROR: &str =
    "this test Agent does not support Inbox mutations";

/// Pending-list boundary for admitted input (`'next-turn' | 'next-step'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum InboxTarget {
    NextTurn,
    NextStep,
}

impl InboxTarget {
    /// The TypeScript wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NextTurn => "next-turn",
            Self::NextStep => "next-step",
        }
    }
}

/// Agent-owned access to pending work, mirroring the oracle `Inbox` interface.
///
/// `start` is a signed index because JavaScript `Array.prototype.splice`
/// counts negative positions back from the end of the list.
pub trait Inbox {
    /// Prompts awaiting individual turns.
    fn next_turn(&self) -> &[Message];
    /// Input awaiting the next step boundary.
    fn next_step(&self) -> &[Message];

    /// Cancel all pending input, clearing next-step before next-turn.
    fn clear(&mut self);

    /// Append one message to a pending list.
    fn append(&mut self, target: InboxTarget, message: Message);

    /// Prepend one message to a pending list.
    fn prepend(&mut self, target: InboxTarget, message: Message);

    /// Replace one pending message in place.
    ///
    /// Returns whether the message was still pending.
    fn replace(&mut self, message_id: &str, message: Message) -> bool;

    /// Remove one pending message.
    ///
    /// Returns whether the message was still pending.
    fn remove(&mut self, message_id: &str) -> bool;

    /// Apply JavaScript splice semantics to one pending list.
    ///
    /// A negative `start` counts back from the end of the list and clamps to
    /// zero; a `start` past the end clamps to the list length; `delete_count`
    /// clamps to the elements after the resolved start. Returns the messages
    /// removed by the splice.
    fn splice(
        &mut self,
        target: InboxTarget,
        start: isize,
        delete_count: usize,
        inserted: Vec<Message>,
    ) -> Vec<Message>;
}

/// Resolve a JavaScript `Array.prototype.splice` start index for `len`.
fn resolve_splice_start(len: usize, start: isize) -> usize {
    if start < 0 {
        (len as isize).saturating_add(start).max(0) as usize
    } else {
        (start as usize).min(len)
    }
}

/// Mutable in-memory Inbox stub backed by two process-local vectors.
///
/// Unlike the production inbox, the stub enforces no message-id uniqueness
/// across lanes and records no durable splices, matching `createInboxStub`.
#[derive(Debug, Clone, Default)]
pub struct InboxStub {
    next_turn: Vec<Message>,
    next_step: Vec<Message>,
}

impl InboxStub {
    fn lane(&self, target: InboxTarget) -> &Vec<Message> {
        match target {
            InboxTarget::NextTurn => &self.next_turn,
            InboxTarget::NextStep => &self.next_step,
        }
    }

    fn lane_mut(&mut self, target: InboxTarget) -> &mut Vec<Message> {
        match target {
            InboxTarget::NextTurn => &mut self.next_turn,
            InboxTarget::NextStep => &mut self.next_step,
        }
    }

    /// Locate one pending message, searching next-turn before next-step.
    fn locate(&self, message_id: &str) -> Option<(InboxTarget, usize)> {
        for target in [InboxTarget::NextTurn, InboxTarget::NextStep] {
            if let Some(index) = self.lane(target).iter().position(|m| m.id() == message_id) {
                return Some((target, index));
            }
        }
        None
    }
}

impl Inbox for InboxStub {
    fn next_turn(&self) -> &[Message] {
        &self.next_turn
    }

    fn next_step(&self) -> &[Message] {
        &self.next_step
    }

    fn clear(&mut self) {
        self.next_step.clear();
        self.next_turn.clear();
    }

    fn append(&mut self, target: InboxTarget, message: Message) {
        self.lane_mut(target).push(message);
    }

    fn prepend(&mut self, target: InboxTarget, message: Message) {
        self.lane_mut(target).insert(0, message);
    }

    fn replace(&mut self, message_id: &str, message: Message) -> bool {
        let Some((target, index)) = self.locate(message_id) else {
            return false;
        };
        self.lane_mut(target)[index] = message;
        true
    }

    fn remove(&mut self, message_id: &str) -> bool {
        let Some((target, index)) = self.locate(message_id) else {
            return false;
        };
        self.lane_mut(target).remove(index);
        true
    }

    fn splice(
        &mut self,
        target: InboxTarget,
        start: isize,
        delete_count: usize,
        inserted: Vec<Message>,
    ) -> Vec<Message> {
        let lane = self.lane_mut(target);
        let start = resolve_splice_start(lane.len(), start);
        let delete_count = delete_count.min(lane.len() - start);
        lane.splice(start..start + delete_count, inserted).collect()
    }
}

/// Create a mutable in-memory Inbox stub for tests that exercise only the
/// public queue operations.
pub fn create_inbox_stub() -> InboxStub {
    InboxStub::default()
}

/// Unsupported Inbox placeholder for Agent stubs whose tests do not exercise
/// Inbox behavior. The pending lists are empty and every mutation panics with
/// the oracle's error message.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedInbox;

impl Inbox for UnsupportedInbox {
    fn next_turn(&self) -> &[Message] {
        &[]
    }

    fn next_step(&self) -> &[Message] {
        &[]
    }

    fn clear(&mut self) {
        panic!("{UNSUPPORTED_INBOX_MUTATION_ERROR}");
    }

    fn append(&mut self, _target: InboxTarget, _message: Message) {
        panic!("{UNSUPPORTED_INBOX_MUTATION_ERROR}");
    }

    fn prepend(&mut self, _target: InboxTarget, _message: Message) {
        panic!("{UNSUPPORTED_INBOX_MUTATION_ERROR}");
    }

    fn replace(&mut self, _message_id: &str, _message: Message) -> bool {
        panic!("{UNSUPPORTED_INBOX_MUTATION_ERROR}");
    }

    fn remove(&mut self, _message_id: &str) -> bool {
        panic!("{UNSUPPORTED_INBOX_MUTATION_ERROR}");
    }

    fn splice(
        &mut self,
        _target: InboxTarget,
        _start: isize,
        _delete_count: usize,
        _inserted: Vec<Message>,
    ) -> Vec<Message> {
        panic!("{UNSUPPORTED_INBOX_MUTATION_ERROR}");
    }
}

/// Create an unsupported Inbox placeholder for Agent stubs whose tests do not
/// exercise Inbox behavior.
pub fn unsupported_inbox() -> UnsupportedInbox {
    UnsupportedInbox
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{ContentBlock, MessageSource, create_user_message};

    fn message(text: &str) -> Message {
        create_user_message(
            vec![ContentBlock::Text {
                text: text.to_owned(),
            }],
            MessageSource::User,
        )
    }

    fn ids(messages: &[Message]) -> Vec<String> {
        messages.iter().map(|m| m.id().to_owned()).collect()
    }

    #[test]
    fn stub_queue_operations_match_the_oracle_fixture() {
        let mut inbox = create_inbox_stub();
        let first_turn = message("first turn");
        let second_turn = message("second turn");
        let first_step = message("first step");
        let edited_turn = message("edited turn");
        let edited_step = message("edited step");

        inbox.append(InboxTarget::NextTurn, first_turn.clone());
        inbox.prepend(InboxTarget::NextTurn, second_turn.clone());
        inbox.append(InboxTarget::NextStep, first_step.clone());
        assert_eq!(
            ids(inbox.next_turn()),
            ids(&[second_turn.clone(), first_turn.clone()])
        );
        assert_eq!(ids(inbox.next_step()), ids(&[first_step.clone()]));

        assert!(inbox.replace(first_turn.id(), edited_turn.clone()));
        assert!(inbox.replace(first_step.id(), edited_step.clone()));
        assert!(!inbox.replace(first_turn.id(), message("missing replacement")));
        assert!(!inbox.remove(first_turn.id()));
        assert_eq!(
            ids(&inbox.splice(InboxTarget::NextTurn, -1, 1, vec![])),
            ids(&[edited_turn])
        );
        assert!(inbox.remove(edited_step.id()));

        inbox.clear();
        assert!(inbox.next_turn().is_empty());
        assert!(inbox.next_step().is_empty());
    }

    #[test]
    fn splice_applies_javascript_index_semantics() {
        let mut inbox = create_inbox_stub();
        for label in ["a", "b", "c", "d"] {
            inbox.append(InboxTarget::NextStep, message(label));
        }

        // Negative start beyond the length clamps to zero; extra deletes clamp.
        let removed = inbox.splice(InboxTarget::NextStep, -100, 2, vec![message("x")]);
        assert_eq!(removed.len(), 2);
        assert_eq!(inbox.next_step().len(), 3);

        // Start past the end appends without removing.
        let removed = inbox.splice(InboxTarget::NextStep, 100, 5, vec![message("y")]);
        assert!(removed.is_empty());
        assert_eq!(inbox.next_step().len(), 4);

        // delete_count clamps to the tail after the resolved start.
        let before = ids(inbox.next_step());
        let removed = inbox.splice(InboxTarget::NextStep, 3, 100, vec![]);
        assert_eq!(removed.len(), 1);
        assert_eq!(ids(inbox.next_step()), before[..3]);
    }

    #[test]
    fn replace_prefers_the_next_turn_lane_on_duplicate_ids() {
        let mut inbox = create_inbox_stub();
        let shared = message("shared");
        let duplicate = Message::User {
            id: shared.id().to_owned(),
            content: shared.content().to_vec(),
            source: shared.source().clone(),
        };
        inbox.append(InboxTarget::NextTurn, shared.clone());
        inbox.append(InboxTarget::NextStep, duplicate);
        let replacement = message("replacement");
        assert!(inbox.replace(shared.id(), replacement.clone()));
        assert_eq!(ids(inbox.next_turn()), ids(&[replacement]));
        assert_eq!(inbox.next_step()[0].id(), shared.id());
    }

    #[test]
    fn unsupported_inbox_exposes_empty_lanes() {
        let inbox = unsupported_inbox();
        assert!(inbox.next_turn().is_empty());
        assert!(inbox.next_step().is_empty());
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support Inbox mutations")]
    fn unsupported_inbox_rejects_clear() {
        unsupported_inbox().clear();
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support Inbox mutations")]
    fn unsupported_inbox_rejects_append() {
        unsupported_inbox().append(InboxTarget::NextTurn, message("turn"));
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support Inbox mutations")]
    fn unsupported_inbox_rejects_prepend() {
        unsupported_inbox().prepend(InboxTarget::NextStep, message("step"));
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support Inbox mutations")]
    fn unsupported_inbox_rejects_replace() {
        unsupported_inbox().replace("id", message("replacement"));
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support Inbox mutations")]
    fn unsupported_inbox_rejects_remove() {
        unsupported_inbox().remove("id");
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support Inbox mutations")]
    fn unsupported_inbox_rejects_splice() {
        unsupported_inbox().splice(InboxTarget::NextTurn, 0, 0, vec![]);
    }

    #[test]
    fn inbox_target_wire_spellings_match_the_oracle() {
        assert_eq!(InboxTarget::NextTurn.as_str(), "next-turn");
        assert_eq!(InboxTarget::NextStep.as_str(), "next-step");
    }
}
