//! Platform-neutral interaction and projection behavior for plan UI surfaces.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use dsh_prelude::serde_json::Value;

use super::{Plan, encode_component, submitted_plan};

/// Host entry point of this pure UI package: the Node half intentionally has no behavior.
pub fn host_apply() {}

/// Name one temporary review within its browser lifetime and Session.
pub fn review_preview_address(session_id: &str, request_key: &str) -> String {
    format!(
        "dsh-resource://plan-review/{}/{}",
        encode_component(session_id),
        encode_component(request_key)
    )
}

/// Recognize temporary plan navigation without interpreting it as logged history.
pub fn is_review_preview_address(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("dsh-resource://plan-review/") else {
        return false;
    };
    let parts: Vec<_> = rest.split('/').collect();
    parts.len() == 2
        && parts
            .iter()
            .all(|part| !part.is_empty() && !part.contains(['?', '#']))
}

/// Transient memory of pending plans already opened automatically.
/// A store handle is reference-like: clones share the same store for the
/// browser lifetime, matching the handle passed into slot registrations.
#[derive(Clone, Debug, Default)]
pub struct PlanReviewStore {
    opened: Rc<RefCell<HashSet<String>>>,
}

/// Create the per-composition pending-review opener store.
pub fn create_plan_review_store() -> PlanReviewStore {
    PlanReviewStore::default()
}

impl PlanReviewStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_opened(&self, review_key: &str) -> bool {
        self.opened.borrow().contains(review_key)
    }

    pub fn mark_opened(&self, review_key: impl Into<String>) {
        self.opened.borrow_mut().insert(review_key.into());
    }

    pub fn opened_keys(&self) -> Vec<String> {
        self.opened.borrow().iter().cloned().collect()
    }
}

impl PartialEq for PlanReviewStore {
    fn eq(&self, other: &Self) -> bool {
        *self.opened.borrow() == *other.opened.borrow()
    }
}
impl Eq for PlanReviewStore {}

/// Identity whose automatic opening survives review component remounts.
pub fn review_identity(call_id: Option<&str>, request_key: &str) -> String {
    match call_id {
        Some(call_id) => format!("call:{call_id}"),
        None => format!("review:{request_key}"),
    }
}

/// Decide the effect run for a pending review.
///
/// Manual opens do not mark the store: a later first automatic open still runs
/// once a Session is mounted. Once automatic opening has happened, remounts and
/// sidebar visibility oscillation never reopen it, while the manual opener stays
/// active. This mirrors the store/effect split in `PlanReviewOpen`.
pub fn automatic_review_open(
    store: &PlanReviewStore,
    identity: &str,
    sidebar_mounted: bool,
    open: impl FnOnce(),
) -> bool {
    if store.is_opened(identity) || !sidebar_mounted {
        return false;
    }
    // Preserve the React effect ordering exactly: the navigation callback runs
    // first; only a callback that returns is recorded as opened.
    open();
    store.mark_opened(identity.to_owned());
    true
}

/// Effective visibility of the composer chip: the host projection's pending bit
/// names an in-flight transition, so the target is `active XOR pending`.
pub fn chip_target(active: bool, pending: bool) -> bool {
    if pending { !active } else { active }
}

/// Local component state for an in-flight `/plan off` execution.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanChipState {
    pub leaving: bool,
    pub error: Option<String>,
}

impl PlanChipState {
    /// A click admitted by the rendered disabled state starts one exit attempt.
    /// Repeated clicks cannot reach this method while `leaving` or `locked`.
    pub fn begin_exit(&mut self, active: bool, pending: bool, locked: bool) -> bool {
        if !chip_target(active, pending) || locked || self.leaving {
            return false;
        }
        self.leaving = true;
        self.error = None;
        true
    }

    /// Settle the injected command promise. `None` is admitted execution; a
    /// failure string is retained until the next attempt, while the projection
    /// alone decides whether the chip remains visible.
    pub fn settle_exit(&mut self, failure: Option<String>) {
        self.leaving = false;
        self.error = failure;
    }

    /// Promise rejection is stringified by the caller and is visually identical
    /// to an admission failure.
    pub fn reject_exit(&mut self, reason: impl Into<String>) {
        self.settle_exit(Some(reason.into()));
    }

    pub fn disabled(&self, locked: bool) -> bool {
        locked || self.leaving
    }
}

/// Conversation match role for one plan invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanMatchRole {
    Start,
    Update,
}

/// Per-invocation identity used by the Conversation assembler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanMatch {
    pub id: String,
    pub role: PlanMatchRole,
}

/// A settled PTC dispatch updates the existing card rather than moving it.
pub fn plan_match(kind: &str, data: &Value) -> Option<PlanMatch> {
    let plan = submitted_plan(kind, data)?;
    Some(PlanMatch {
        id: plan.call_id,
        role: if kind == "tool/ptc-dispatch" {
            PlanMatchRole::Update
        } else {
            PlanMatchRole::Start
        },
    })
}

/// Event portion needed to recover the submitted version and original position.
/// Definition `start`: retain the complete submitted plan from the start match.
/// The assembler only invokes this after `plan_match` accepted the event.
pub fn plan_start(kind: &str, data: &Value) -> Plan {
    submitted_plan(kind, data).expect("plan definition start match is valid")
}

/// Definition `update`: a PTC settlement retains the originally submitted version.
pub fn plan_update(state: Plan) -> Plan {
    state
}

pub struct PlanEventContext<'a> {
    pub kind: &'a str,
    pub data: &'a Value,
    pub seq: u64,
    pub location: Value,
}

/// Hidden Chat node produced for turn-tail card projection.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanViewNode {
    pub key: String,
    pub kind: &'static str,
    pub target: &'static str,
    pub visibility: &'static str,
    pub id: String,
    pub anchor_seq: u64,
    pub location: Value,
    pub data: Plan,
}

/// Build the hidden Conversation node from current state, or recover a cropped
/// PTC start from the first retained match. Updates never replace the submitted
/// version because `update` returns the existing state unchanged.
pub fn build_plan_view_node(
    key: impl Into<String>,
    id: impl Into<String>,
    state: Option<Plan>,
    start: Option<PlanEventContext<'_>>,
    matches: &[PlanEventContext<'_>],
) -> Option<PlanViewNode> {
    let start = start.or_else(|| {
        matches.first().map(|event| PlanEventContext {
            kind: event.kind,
            data: event.data,
            seq: event.seq,
            location: event.location.clone(),
        })
    });
    let start = start?;
    let data = state.or_else(|| submitted_plan(start.kind, start.data))?;
    Some(PlanViewNode {
        key: key.into(),
        kind: "submitted-plan",
        target: "chat",
        visibility: "hidden",
        id: id.into(),
        anchor_seq: start.seq,
        location: start.location,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn temporary_review_addresses_round_trip_only_their_public_shape() {
        let address = review_preview_address("session / 中文", "window:question:1");
        assert_eq!(
            address,
            "dsh-resource://plan-review/session%20%2F%20%E4%B8%AD%E6%96%87/window%3Aquestion%3A1"
        );
        assert!(is_review_preview_address(&address));
        assert!(is_review_preview_address(
            "dsh-resource://plan-review/not-percent-decoded/%"
        ));
        for invalid in [
            "dsh-resource://plan/session/call",
            "dsh-resource://plan-review/only",
            "dsh-resource://plan-review/a/b/c",
            "dsh-resource://plan-review//b",
            "dsh-resource://plan-review/a/b?x",
        ] {
            assert!(!is_review_preview_address(invalid), "{invalid}");
        }
    }

    #[test]
    fn automatic_opening_is_once_per_identity_after_sidebar_mount() {
        let mut store = PlanReviewStore::new();
        let identity = review_identity(Some("call:1"), "question:1");
        assert!(!automatic_review_open(&mut store, &identity, false, || {}));
        assert!(automatic_review_open(&mut store, &identity, true, || {}));
        assert!(!automatic_review_open(&mut store, &identity, true, || {}));
        assert_eq!(store.opened_keys(), ["call:call:1"]);
        let mut other = PlanReviewStore::new();
        assert!(automatic_review_open(&mut other, &identity, true, || {}));
        let shared = store.clone();
        assert!(shared.is_opened(&identity));
    }

    #[test]
    fn chip_visibility_is_the_projection_target_not_optimism() {
        assert!(!chip_target(false, false));
        assert!(chip_target(true, false));
        assert!(chip_target(false, true));
        assert!(!chip_target(true, true));
        let mut state = PlanChipState::default();
        assert!(!state.begin_exit(true, true, false));
        assert!(state.begin_exit(true, false, false));
        assert!(!state.begin_exit(true, false, false));
        state.reject_exit("socket closed");
        assert_eq!(state.error.as_deref(), Some("socket closed"));
        assert!(state.begin_exit(true, false, false));
        assert_eq!(state.error, None);
    }

    #[test]
    fn settled_ptc_dispatches_update_the_existing_hidden_card() {
        let data = json!({
            "name":"exit_plan_mode", "subCallId":"ptc", "arguments":{"plan":"# Saved"}
        });
        assert_eq!(
            plan_match("tool/ptc-dispatch", &data),
            Some(PlanMatch {
                id: "ptc".into(),
                role: PlanMatchRole::Update
            })
        );
        let event = PlanEventContext {
            kind: "tool/ptc-dispatch",
            data: &data,
            seq: 21,
            location: json!({"kind":"unresolved"}),
        };
        let node = build_plan_view_node("plan", "ptc", None, None, &[event]).expect("recover");
        assert_eq!(node.anchor_seq, 21);
        assert_eq!(node.data.title, "Saved");
    }
}
