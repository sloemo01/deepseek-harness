//! Event-sourced inbox state used by Chat message classification.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::framework::{ConversationMatchResult, SessionEventLike};

/// Minimal pending identity retained while replaying durable inbox splices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InboxIdentity {
    pub id: String,
    pub source: Value,
}

/// Client-side structural view of the host-owned inbox event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxSplice {
    pub start: i64,
    #[serde(default)]
    pub removed_count: Option<u64>,
    #[serde(default)]
    pub inserted: Vec<InboxIdentity>,
    #[serde(default)]
    pub outcome: Option<String>,
}

/// Persistent pending inbox state. Splice chains are boxed exactly so replay
/// does not materialize every unclaimed batch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PendingState {
    Snapshot {
        ids: Vec<InboxIdentity>,
    },
    Splice {
        previous: Box<PendingState>,
        start: i64,
        removed_count: u64,
        inserted: Vec<InboxIdentity>,
    },
}

impl PendingState {
    pub fn empty() -> Self {
        Self::Snapshot { ids: Vec::new() }
    }
}

/// Persistent Inbox state after one durable Inbox splice.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxState {
    pub pending: PendingState,
    pub current_claimed: HashSet<String>,
    /// Seq of the latest entered claim, or -1 before one.
    pub claim_seq: i64,
    pub first_claimed_human: Option<String>,
}

impl Default for InboxState {
    fn default() -> Self {
        Self {
            pending: PendingState::empty(),
            current_claimed: HashSet::new(),
            claim_seq: -1,
            first_claimed_human: None,
        }
    }
}

fn js_start(start: i64, len: usize) -> usize {
    if start < 0 {
        len.saturating_sub((-start) as usize)
    } else {
        (start as usize).min(len)
    }
}

fn splice_identities(
    pending: &mut Vec<InboxIdentity>,
    start: i64,
    removed_count: u64,
    inserted: &[InboxIdentity],
) -> Vec<InboxIdentity> {
    let start = js_start(start, pending.len());
    let end = start
        .saturating_add(removed_count as usize)
        .min(pending.len());
    let removed = pending[start..end].to_vec();
    let mut tail = pending.split_off(start);
    drop(tail.drain(..end - start));
    pending.extend(inserted.iter().cloned());
    pending.append(&mut tail);
    removed
}

/// Materialize a persistent splice chain only when a batch is claimed.
pub fn materialize_pending(state: &PendingState) -> Vec<InboxIdentity> {
    let mut splices = Vec::new();
    let mut current = state;
    while let PendingState::Splice { previous, .. } = current {
        splices.push(current);
        current = previous;
    }
    let mut pending = match current {
        PendingState::Snapshot { ids } => ids.clone(),
        PendingState::Splice { .. } => unreachable!("splice chain walk ends at a snapshot"),
    };
    for splice in splices.into_iter().rev() {
        let PendingState::Splice {
            start,
            removed_count,
            inserted,
            ..
        } = splice
        else {
            unreachable!("filtered splice chain entry");
        };
        splice_identities(&mut pending, *start, *removed_count, inserted);
    }
    pending
}

/// Remove inserted ids that had belonged to the prior claim.
pub fn without_inserted(claimed: &HashSet<String>, inserted: &[InboxIdentity]) -> HashSet<String> {
    let mut next = claimed.clone();
    for identity in inserted {
        next.remove(&identity.id);
    }
    next
}

/// Apply one Inbox splice under the AgentLoop's durable event ordering.
/// An entered claim logs its complete message batch before another claim; a
/// rejected claim logs no messages, so only the current claim can classify a
/// later `user/message`.
pub fn apply_splice(previous: Option<&InboxState>, splice: &InboxSplice, seq: u64) -> InboxState {
    let prior_pending = previous.map_or_else(PendingState::empty, |state| state.pending.clone());
    let removed_count = splice.removed_count.unwrap_or(0);
    if removed_count > 0 && splice.outcome.as_deref() != Some("canceled") {
        let mut pending = materialize_pending(&prior_pending);
        let removed =
            splice_identities(&mut pending, splice.start, removed_count, &splice.inserted);
        return InboxState {
            pending: PendingState::Snapshot { ids: pending },
            current_claimed: removed.iter().map(|message| message.id.clone()).collect(),
            claim_seq: seq as i64,
            first_claimed_human: removed
                .iter()
                .find(|message| message.source.get("kind").and_then(Value::as_str) == Some("user"))
                .map(|message| message.id.clone()),
        };
    }
    let empty_claimed;
    let prior_claimed = match previous {
        Some(state) => &state.current_claimed,
        None => {
            empty_claimed = HashSet::new();
            &empty_claimed
        }
    };
    let current_claimed = without_inserted(prior_claimed, &splice.inserted);
    InboxState {
        pending: PendingState::Splice {
            previous: Box::new(prior_pending),
            start: splice.start,
            removed_count,
            inserted: splice.inserted.clone(),
        },
        current_claimed,
        claim_seq: previous.map_or(-1, |state| state.claim_seq),
        first_claimed_human: previous.and_then(|state| state.first_claimed_human.clone()),
    }
}

/// Inbox population target owned by the AgentLoop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxTarget {
    NextStep,
    NextTurn,
}

impl InboxTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NextStep => "next-step",
            Self::NextTurn => "next-turn",
        }
    }

    pub fn definition_kind(self) -> String {
        format!("inbox-{}", self.as_str())
    }
}

/// Match one durable splice for the target-specific state-only definition.
pub fn inbox_match(
    target: InboxTarget,
    event: &SessionEventLike,
) -> Option<ConversationMatchResult> {
    if event.event_type == "agent/inbox/spliced"
        && event.data_str("target") == Some(target.as_str())
    {
        Some(ConversationMatchResult::start(event.seq.to_string()))
    } else {
        None
    }
}

/// Deserialize and apply the start event exactly as the Definition's `start`.
pub fn inbox_start(
    target: InboxTarget,
    previous: Option<&InboxState>,
    event: &SessionEventLike,
) -> Result<InboxState, String> {
    if event.event_type != "agent/inbox/spliced" {
        return Err("inbox start requires agent/inbox/spliced".into());
    }
    if event.data_str("target") != Some(target.as_str()) {
        return Err(format!(
            "inbox-{} start received the wrong target",
            target.as_str()
        ));
    }
    let splice: InboxSplice = serde_json::from_value(event.data.clone())
        .map_err(|error| format!("invalid agent/inbox/spliced payload: {error}"))?;
    Ok(apply_splice(previous, &splice, event.seq))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(id: &str, kind: &str) -> InboxIdentity {
        InboxIdentity {
            id: id.into(),
            source: json!({"kind":kind}),
        }
    }

    #[test]
    fn claim_materializes_pending_chain_and_first_human() {
        let first = InboxSplice {
            start: 0,
            removed_count: None,
            inserted: vec![id("a", "user"), id("b", "agent")],
            outcome: None,
        };
        let state = apply_splice(None, &first, 1);
        assert_eq!(state.claim_seq, -1);
        let second = InboxSplice {
            start: 0,
            removed_count: Some(2),
            inserted: vec![],
            outcome: None,
        };
        let claimed = apply_splice(Some(&state), &second, 2);
        assert_eq!(claimed.claim_seq, 2);
        assert!(claimed.current_claimed.contains("a"));
        assert_eq!(claimed.first_claimed_human.as_deref(), Some("a"));
    }

    #[test]
    fn canceled_removal_is_not_a_claim() {
        let splice = InboxSplice {
            start: 0,
            removed_count: Some(1),
            inserted: vec![id("x", "user")],
            outcome: Some("canceled".into()),
        };
        let state = apply_splice(None, &splice, 7);
        assert_eq!(state.claim_seq, -1);
        assert!(state.current_claimed.is_empty());
    }
}
