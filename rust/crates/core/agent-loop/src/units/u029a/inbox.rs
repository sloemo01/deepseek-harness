//! Durable inbox splice semantics, ported exactly from
//! `packages/core/agent-loop/src/inbox.ts`.
//!
//! The oracle inbox is a projection-backed command facade: every mutation is
//! normalized against the current projection state, committed as one
//! `agent/inbox/spliced` session event, and published through agent-scoped
//! `inserted` / `discarded` / `claimed` notifications. The durable fold
//! re-validates coordinates strictly and rejects duplicate pending identities.
//!
//! Session commit and event dispatch live outside this crate unit, so each
//! mutation here returns the exact splice event to append plus the ordered
//! notifications the commit owner must publish, in publication order.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Inbox lane (`next-turn` vs `next-step`), wire spelling exactly as persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum InboxTarget {
    NextTurn,
    NextStep,
}

impl InboxTarget {
    /// Both lanes in dedupe order: the spliced lane first, then the other.
    fn dedupe_order(self) -> [InboxTarget; 2] {
        match self {
            InboxTarget::NextTurn => [InboxTarget::NextTurn, InboxTarget::NextStep],
            InboxTarget::NextStep => [InboxTarget::NextStep, InboxTarget::NextTurn],
        }
    }
}

/// Backwards-compatible alias for the lane enum used by the first shallow port.
pub type InboxLane = InboxTarget;

/// One pending user message.
///
/// Pending messages round-trip the session log as lossless JSON; the typed
/// projection only requires the `id` string every `createUserMessage` carries.
/// The full value is retained verbatim so no future UserMessage field is lost.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingMessage {
    id: String,
    value: Value,
}

impl PendingMessage {
    /// Wrap one lossless message value, requiring its `id` string.
    pub fn new(value: Value) -> Result<Self, InboxError> {
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .ok_or(InboxError::MissingMessageId)?;
        Ok(Self {
            id: id.to_owned(),
            value,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The complete lossless message JSON.
    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn into_value(self) -> Value {
        self.value
    }
}

impl Serialize for PendingMessage {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PendingMessage {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::new(value).map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// Backwards-compatible alias retained from the first shallow port.
pub type InboxMessage = PendingMessage;

/// Normalized `agent/inbox/spliced` session event payload.
///
/// `removedCount` is omitted when zero and `outcome` is omitted unless the
/// removal is a discard, matching the oracle's conditional construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InboxSpliceEvent {
    pub target: InboxTarget,
    pub start: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub removed_count: usize,
    #[serde(default)]
    pub inserted: Vec<PendingMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Mutation failures whose messages are part of the oracle's exact behavior.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InboxError {
    #[error("message \"{0}\" is already pending")]
    AlreadyPending(String),
    #[error("pending user message is missing its `id` string")]
    MissingMessageId,
    #[error("invalid inbox splice")]
    InvalidSplice,
}

/// The two-lane projection state (`{ 'next-turn': [], 'next-step': [] }`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub struct InboxState {
    pub next_turn: Vec<PendingMessage>,
    pub next_step: Vec<PendingMessage>,
}

impl InboxState {
    pub fn lane(&self, target: InboxTarget) -> &[PendingMessage] {
        match target {
            InboxTarget::NextTurn => &self.next_turn,
            InboxTarget::NextStep => &self.next_step,
        }
    }

    fn lane_mut(&mut self, target: InboxTarget) -> &mut Vec<PendingMessage> {
        match target {
            InboxTarget::NextTurn => &mut self.next_turn,
            InboxTarget::NextStep => &mut self.next_step,
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.next_turn.is_empty() || !self.next_step.is_empty()
    }
}

/// Enforce unique pending identities across both lanes, spliced lane first.
fn check_duplicates(
    state: &InboxState,
    target: InboxTarget,
    candidate: &[PendingMessage],
) -> Result<(), InboxError> {
    let mut ids = std::collections::HashSet::new();
    for lane in target.dedupe_order() {
        let messages: &[PendingMessage] = if lane == target {
            candidate
        } else {
            state.lane(lane)
        };
        for message in messages {
            if !ids.insert(message.id().to_owned()) {
                return Err(InboxError::AlreadyPending(message.id().to_owned()));
            }
        }
    }
    Ok(())
}

/// The result of one committed mutation: the durable splice event plus the
/// notifications the oracle publishes after the commit, in publication order.
#[derive(Debug, Clone, PartialEq)]
pub struct InboxMutation {
    /// The exact `agent/inbox/spliced` payload to append. `None` for the
    /// zero-removal zero-insertion no-op the oracle short-circuits.
    pub event: Option<InboxSpliceEvent>,
    /// Messages removed by the splice, in lane order.
    pub removed: Vec<PendingMessage>,
    /// `agent/inbox/discarded` payloads, one per discarded removal, in order.
    /// Non-empty only for discarding mutations (`splice`, `clear`).
    pub discarded: Vec<PendingMessage>,
    /// `agent/inbox/inserted` payloads, one per insertion, in order.
    pub inserted: Vec<PendingMessage>,
}

/// Replicate `Array.prototype.toSpliced` coordinate normalization exactly,
/// including the oracle's NaN and infinities handling.
fn normalize_coordinates(lane_len: usize, start: f64, delete_count: f64) -> (usize, usize) {
    let truncated_start = start.trunc();
    let offset = if truncated_start.is_nan() {
        0.0
    } else {
        truncated_start
    };
    let len = lane_len as f64;
    let actual_start = if offset < 0.0 {
        (len + offset).max(0.0)
    } else {
        offset.min(len)
    };
    let truncated_delete = delete_count.trunc();
    let count = if truncated_delete.is_nan() {
        0.0
    } else {
        truncated_delete
    };
    let actual_delete = count.max(0.0).min(len - actual_start);
    (actual_start as usize, actual_delete as usize)
}

/// Driver-owned durable Inbox implementation mirroring `ReactLoopInbox`.
///
/// The oracle reads projection state that the session log owns; this port owns
/// the same state in memory and yields the durable events a session-owning
/// integration must commit in order. All normalization, dedupe, notification
/// ordering, and no-op semantics are exact.
#[derive(Debug, Clone, Default)]
pub struct ReactLoopInbox {
    state: InboxState,
}

impl ReactLoopInbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuild a facade from reconstructed projection state.
    pub fn from_state(state: InboxState) -> Self {
        Self { state }
    }

    pub fn state(&self) -> &InboxState {
        &self.state
    }

    /// Prompts awaiting individual turns.
    pub fn next_turn(&self) -> &[PendingMessage] {
        &self.state.next_turn
    }

    /// Input awaiting the next step boundary.
    pub fn next_step(&self) -> &[PendingMessage] {
        &self.state.next_step
    }

    /// Whether either pending-message list contains work.
    pub fn has_pending(&self) -> bool {
        self.state.has_pending()
    }

    /// Apply standard splice semantics and record the normalized result.
    /// `start` and `delete_count` accept the full IEEE range the oracle's
    /// numeric coordinates accept (`NaN`, infinities, fractions).
    pub fn splice(
        &mut self,
        target: InboxTarget,
        start: f64,
        delete_count: f64,
        inserted: Vec<PendingMessage>,
    ) -> Result<InboxMutation, InboxError> {
        self.mutate(target, start, delete_count, inserted, true)
    }

    /// Append one message to a pending list.
    pub fn append(
        &mut self,
        target: InboxTarget,
        message: PendingMessage,
    ) -> Result<InboxMutation, InboxError> {
        let start = self.state.lane(target).len() as f64;
        self.splice(target, start, 0.0, vec![message])
    }

    /// Prepend one message to a pending list.
    pub fn prepend(
        &mut self,
        target: InboxTarget,
        message: PendingMessage,
    ) -> Result<InboxMutation, InboxError> {
        self.splice(target, 0.0, 0.0, vec![message])
    }

    /// Replace one pending message in place; `None` when no longer pending.
    pub fn replace(
        &mut self,
        message_id: &str,
        new_message: PendingMessage,
    ) -> Result<Option<InboxMutation>, InboxError> {
        let Some((target, index)) = self.locate(message_id) else {
            return Ok(None);
        };
        self.splice(target, index as f64, 1.0, vec![new_message])
            .map(Some)
    }

    /// Remove one pending message; `None` when no longer pending.
    pub fn remove(&mut self, message_id: &str) -> Result<Option<InboxMutation>, InboxError> {
        let Some((target, index)) = self.locate(message_id) else {
            return Ok(None);
        };
        self.splice(target, index as f64, 1.0, Vec::new()).map(Some)
    }

    /// Durably cancel all pending input, clearing next-step before next-turn.
    pub fn clear(&mut self) -> Vec<InboxMutation> {
        let mut effects = Vec::new();
        // The oracle issues both splices unconditionally; empty lanes no-op.
        if let Ok(effect) = self.splice(
            InboxTarget::NextStep,
            0.0,
            self.next_step().len() as f64,
            Vec::new(),
        ) {
            effects.push(effect);
        }
        if let Ok(effect) = self.splice(
            InboxTarget::NextTurn,
            0.0,
            self.next_turn().len() as f64,
            Vec::new(),
        ) {
            effects.push(effect);
        }
        effects
    }

    /// Remove and return the complete batch proposed for one step: all
    /// next-step input followed by at most one queued turn when `target` is
    /// `next-turn`. Claimed messages are reported in claimed order with the
    /// owning turn number; claims never discard.
    pub fn claim(&mut self, target: InboxTarget, turn: u64) -> Result<ClaimedBatch, InboxError> {
        let mut effects = Vec::new();
        let mut claimed = Vec::new();
        let first = self.mutate(
            InboxTarget::NextStep,
            0.0,
            self.next_step().len() as f64,
            Vec::new(),
            false,
        )?;
        claimed.extend(first.removed.clone());
        effects.push(first);
        if target == InboxTarget::NextTurn {
            let second = self.mutate(InboxTarget::NextTurn, 0.0, 1.0, Vec::new(), false)?;
            claimed.extend(second.removed.clone());
            effects.push(second);
        }
        let claims = claimed
            .iter()
            .map(|message| (message.clone(), turn))
            .collect();
        Ok(ClaimedBatch {
            claimed,
            claims,
            effects,
        })
    }

    /// Locate one pending identity across both owned lists.
    fn locate(&self, message_id: &str) -> Option<(InboxTarget, usize)> {
        for target in [InboxTarget::NextTurn, InboxTarget::NextStep] {
            if let Some(index) = self
                .state
                .lane(target)
                .iter()
                .position(|m| m.id() == message_id)
            {
                return Some((target, index));
            }
        }
        None
    }

    /// Commit one normalized mutation and produce its ordered notifications.
    fn mutate(
        &mut self,
        target: InboxTarget,
        start: f64,
        delete_count: f64,
        inserted: Vec<PendingMessage>,
        discard_removed: bool,
    ) -> Result<InboxMutation, InboxError> {
        let lane_len = self.state.lane(target).len();
        let (actual_start, actual_delete_count) =
            normalize_coordinates(lane_len, start, delete_count);
        if actual_delete_count == 0 && inserted.is_empty() {
            return Ok(InboxMutation {
                event: None,
                removed: Vec::new(),
                discarded: Vec::new(),
                inserted: Vec::new(),
            });
        }
        // Build the candidate lane exactly as `toSpliced` would.
        let lane = self.state.lane_mut(target);
        let mut candidate = Vec::with_capacity(lane.len() - actual_delete_count + inserted.len());
        candidate.extend_from_slice(&lane[..actual_start]);
        candidate.extend(inserted.iter().cloned());
        candidate.extend_from_slice(&lane[actual_start + actual_delete_count..]);
        check_duplicates(&self.state, target, &candidate)?;

        let outcome = if discard_removed && actual_delete_count > 0 {
            Some("canceled".to_owned())
        } else {
            None
        };
        let lane = self.state.lane_mut(target);
        let removed: Vec<PendingMessage> = lane
            .splice(
                actual_start..actual_start + actual_delete_count,
                inserted.iter().cloned(),
            )
            .collect();
        let event = InboxSpliceEvent {
            target,
            start: actual_start,
            removed_count: actual_delete_count,
            inserted: inserted.clone(),
            outcome,
        };
        let discarded = if discard_removed {
            removed.clone()
        } else {
            Vec::new()
        };
        Ok(InboxMutation {
            event: Some(event),
            removed,
            discarded,
            inserted,
        })
    }
}

/// One claimed batch plus its per-message `(message, turn)` notifications.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimedBatch {
    /// Claimed messages in order: all next-step input, then the queued turn.
    pub claimed: Vec<PendingMessage>,
    /// `agent/inbox/claimed` payloads in emission order.
    pub claims: Vec<(PendingMessage, u64)>,
    /// The underlying mutation effects in commit order.
    pub effects: Vec<InboxMutation>,
}

/// Failure of the durable reconstruction fold, with the oracle's exact
/// wrapping: the cause message and the seq-qualified outer message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid persisted inbox splice at session seq {seq}")]
pub struct InboxProjectionError {
    pub seq: u64,
    #[source]
    pub cause: InboxError,
}

/// The durable fold (`inboxProjectionDefinition.apply`): validate persisted
/// splice coordinates strictly, then apply and dedupe. Unlike live mutations,
/// reconstruction rejects out-of-range or fractional-free-but-invalid
/// coordinates instead of normalizing them.
pub fn apply_inbox_splice(
    state: &InboxState,
    splice: &InboxSpliceEvent,
    seq: u64,
) -> Result<InboxState, InboxProjectionError> {
    let fail = |cause: InboxError| InboxProjectionError { seq, cause };
    let inbox = state.lane(splice.target);
    let removed_count = splice.removed_count;
    if splice.start > inbox.len() || splice.start + removed_count > inbox.len() {
        return Err(fail(InboxError::InvalidSplice));
    }
    let mut next = Vec::with_capacity(inbox.len() - removed_count + splice.inserted.len());
    next.extend_from_slice(&inbox[..splice.start]);
    next.extend(splice.inserted.iter().cloned());
    next.extend_from_slice(&inbox[splice.start + removed_count..]);

    // The dedupe scan pairs the candidate lane with the untouched other lane,
    // spliced lane first, exactly like the oracle fold.
    check_duplicates(state, splice.target, &next).map_err(|cause| fail(cause))?;
    let mut result = state.clone();
    match splice.target {
        InboxTarget::NextTurn => result.next_turn = next,
        InboxTarget::NextStep => result.next_step = next,
    }
    Ok(result)
}

/// Convenience fold over an ordered durable splice history.
pub fn fold_inbox_history<'a>(
    splices: impl IntoIterator<Item = (u64, &'a InboxSpliceEvent)>,
) -> Result<InboxState, InboxProjectionError> {
    let mut state = InboxState::default();
    for (seq, splice) in splices {
        state = apply_inbox_splice(&state, splice, seq)?;
    }
    Ok(state)
}
