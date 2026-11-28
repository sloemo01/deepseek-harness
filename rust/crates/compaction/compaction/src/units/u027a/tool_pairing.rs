//! Tool-pairing balance over a session surface.
//!
//! Compaction changes surface positions, so safe cuts derive from tool-call and
//! tool-result content in current surface order rather than step markers. This
//! is a direct port of the TypeScript incremental cache: each cut is balanced
//! exactly when no unanswered model tool call crosses it.

use std::collections::HashMap;
use std::sync::Mutex;

use dsh_core::events::EventEnvelope;
use dsh_core::ids::SessionSeq;
use serde_json::Value;

/// Narrow read seam required from the canonical Session implementation.
///
/// CROSS-LANE FACADE: the Rust Session lane is still landing. Its owner should
/// implement (or adapt) this trait using the same current-generation surface
/// semantics as TypeScript `session.surface`; `event_at` must return the event
/// currently stored at the requested log sequence without replay mutation.
pub trait CompactionSessionSurface {
    /// Current surface node seqs in surface order.
    fn surface_nodes(&self) -> &[SessionSeq];
    /// Monotonic surface rewrite generation.
    fn surface_replace_generation(&self) -> u64;
    /// Immutable event lookup by log sequence.
    fn event_at(&self, seq: SessionSeq) -> Option<&EventEnvelope>;
    /// Algorithm-owned balance cache stored beside this session.
    ///
    /// TypeScript stores the state in a `WeakMap<Session, BalanceCache>`.
    /// Rust cannot key a weak map by an object-safe session facade without an
    /// existing strong owner, so the canonical Session implementation owns this
    /// cache value instead. The cache remains private to this algorithm and is
    /// never part of durable session state.
    fn tool_pairing_balance(&self) -> &ToolPairingBalance;
}

/// Failures produced for corrupt surfaces or seqs outside current membership.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolPairingError {
    MissingEvent(SessionSeq),
    UnmatchedToolResult(SessionSeq),
    SeqNotFound(SessionSeq),
}

impl std::fmt::Display for ToolPairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingEvent(seq) => write!(
                f,
                "tool-pairing balance: surface seq {} has no matching session event (corrupt surface)",
                seq.get()
            ),
            Self::UnmatchedToolResult(seq) => write!(
                f,
                "tool-pairing balance: tool/result at surface seq {} has no matching tool-call (corrupt surface)",
                seq.get()
            ),
            Self::SeqNotFound(seq) => write!(
                f,
                "tool-pairing balance: surface seq {} not found",
                seq.get()
            ),
        }
    }
}

impl std::error::Error for ToolPairingError {}

#[derive(Clone, Debug)]
struct BalanceCache {
    generation: u64,
    /// Balance of every surface cut. A surface of N sequences has N + 1 cuts.
    cut_balanced: Vec<bool>,
    index_by_seq: HashMap<SessionSeq, usize>,
    in_progress_tool_calls: i64,
}

impl BalanceCache {
    fn empty(generation: u64) -> Self {
        Self {
            generation,
            cut_balanced: vec![true],
            index_by_seq: HashMap::new(),
            in_progress_tool_calls: 0,
        }
    }
}

/// Return how one surface event changes the in-progress tool-call count.
fn event_delta(event: &EventEnvelope) -> i64 {
    match event.kind.as_str() {
        "assistant/message" => event
            .data
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array)
            .map(|content| {
                content
                    .iter()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool-call"))
                    .count() as i64
            })
            .unwrap_or(0),
        "tool/result" => -1,
        _ => 0,
    }
}

/// Fold surface sequences not yet in `cache` into its balance state.
///
/// The unseen tail is validated completely before mutation, so a corrupt append
/// cannot leave a partially advanced cache behind.
fn extend_cache<S: CompactionSessionSurface + ?Sized>(
    session: &S,
    cache: &mut BalanceCache,
    seqs: &[SessionSeq],
) -> Result<(), ToolPairingError> {
    let processed = cache.cut_balanced.len() - 1;
    let tail = &seqs[processed.min(seqs.len())..];
    let mut pending_cuts = Vec::with_capacity(tail.len());
    let mut in_progress_tool_calls = cache.in_progress_tool_calls;

    for &seq in tail {
        let event = session.event_at(seq);
        if event.is_none_or(|event| event.seq != seq) {
            return Err(ToolPairingError::MissingEvent(seq));
        }
        in_progress_tool_calls += event_delta(event.unwrap());
        if in_progress_tool_calls < 0 {
            return Err(ToolPairingError::UnmatchedToolResult(seq));
        }
        pending_cuts.push(in_progress_tool_calls == 0);
    }

    for (offset, &seq) in tail.iter().enumerate() {
        cache.index_by_seq.insert(seq, processed + offset);
    }
    cache.cut_balanced.extend(pending_cuts);
    cache.in_progress_tool_calls = in_progress_tool_calls;
    Ok(())
}

/// Per-session incremental balance owner.
///
/// TypeScript hides this state in a `WeakMap<Session, BalanceCache>`; the Rust
/// session facade owns one of these values and exposes it through
/// [`CompactionSessionSurface::tool_pairing_balance`]. The rebuild and
/// append-invalidation behavior is identical: generation changes or a shorter
/// surface rebuild from the empty surface; same-generation growth validates and
/// appends only the unseen tail.
#[derive(Debug, Default)]
pub struct ToolPairingBalance {
    cache: Mutex<Option<BalanceCache>>,
}

impl ToolPairingBalance {
    pub fn new() -> Self {
        Self::default()
    }

    fn synchronized_cache<'a, S: CompactionSessionSurface + ?Sized>(
        cache: &'a mut Option<BalanceCache>,
        session: &S,
    ) -> Result<&'a BalanceCache, ToolPairingError> {
        let seqs = session.surface_nodes();
        let generation = session.surface_replace_generation();
        let rebuild = match cache.as_ref() {
            None => true,
            Some(cache) => {
                cache.generation != generation || cache.cut_balanced.len() - 1 > seqs.len()
            }
        };

        if rebuild {
            let mut rebuilt = BalanceCache::empty(generation);
            extend_cache(session, &mut rebuilt, seqs)?;
            *cache = Some(rebuilt);
        } else if cache
            .as_ref()
            .is_some_and(|cache| cache.cut_balanced.len() - 1 < seqs.len())
        {
            extend_cache(session, cache.as_mut().unwrap(), seqs)?;
        }

        Ok(cache.as_ref().unwrap())
    }

    fn cut_balance<S: CompactionSessionSurface + ?Sized>(
        &self,
        session: &S,
        seq: SessionSeq,
        offset: usize,
    ) -> Result<bool, ToolPairingError> {
        let mut state = self.cache.lock().unwrap();
        let cache = Self::synchronized_cache(&mut state, session)?;
        let Some(&index) = cache.index_by_seq.get(&seq) else {
            return Err(ToolPairingError::SeqNotFound(seq));
        };
        cache
            .cut_balanced
            .get(index + offset)
            .copied()
            .ok_or(ToolPairingError::SeqNotFound(seq))
    }

    /// Whether the cut immediately before a current surface sequence is balanced.
    pub(crate) fn balanced_before<S: CompactionSessionSurface + ?Sized>(
        &self,
        session: &S,
        seq: SessionSeq,
    ) -> Result<bool, ToolPairingError> {
        self.cut_balance(session, seq, 0)
    }

    /// Whether the cut immediately after a current surface sequence is balanced.
    pub(crate) fn balanced_after<S: CompactionSessionSurface + ?Sized>(
        &self,
        session: &S,
        seq: SessionSeq,
    ) -> Result<bool, ToolPairingError> {
        self.cut_balance(session, seq, 1)
    }
}

/// Cached convenience form of [`ToolPairingBalance`].
///
/// Repeated calls use the cache owned by the supplied session, matching the
/// TypeScript WeakMap behavior: unchanged surfaces perform no event reads.
pub fn tool_pairing_balanced_before<S: CompactionSessionSurface + ?Sized>(
    session: &S,
    seq: SessionSeq,
) -> Result<bool, ToolPairingError> {
    session.tool_pairing_balance().balanced_before(session, seq)
}

/// Cached convenience form of [`ToolPairingBalance`].
pub fn tool_pairing_balanced_after<S: CompactionSessionSurface + ?Sized>(
    session: &S,
    seq: SessionSeq,
) -> Result<bool, ToolPairingError> {
    session.tool_pairing_balance().balanced_after(session, seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct FakeSession {
        nodes: Vec<SessionSeq>,
        generation: u64,
        events: HashMap<SessionSeq, EventEnvelope>,
        balance: ToolPairingBalance,
        event_reads: std::cell::Cell<usize>,
    }

    impl FakeSession {
        fn new(
            nodes: Vec<SessionSeq>,
            generation: u64,
            events: HashMap<SessionSeq, EventEnvelope>,
        ) -> Self {
            Self {
                nodes,
                generation,
                events,
                balance: ToolPairingBalance::new(),
                event_reads: std::cell::Cell::new(0),
            }
        }
    }

    impl CompactionSessionSurface for FakeSession {
        fn surface_nodes(&self) -> &[SessionSeq] {
            &self.nodes
        }

        fn surface_replace_generation(&self) -> u64 {
            self.generation
        }

        fn event_at(&self, seq: SessionSeq) -> Option<&EventEnvelope> {
            self.event_reads.set(self.event_reads.get() + 1);
            self.events.get(&seq)
        }

        fn tool_pairing_balance(&self) -> &ToolPairingBalance {
            &self.balance
        }
    }

    fn seq(value: u64) -> SessionSeq {
        SessionSeq::try_from(value).unwrap()
    }

    fn envelope(seq: SessionSeq, kind: &str, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.to_owned(),
            seq,
            time: 0,
            data,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    fn assistant(seq: SessionSeq, calls: usize) -> EventEnvelope {
        let content = (0..calls)
            .map(|index| {
                json!({"type":"tool-call","id":format!("call-{index}"),"name":"tool","arguments":"{}"})
            })
            .collect::<Vec<_>>();
        envelope(
            seq,
            "assistant/message",
            json!({"message":{"content":content}}),
        )
    }

    fn result(seq: SessionSeq) -> EventEnvelope {
        envelope(seq, "tool/result", json!({"result":{}}))
    }

    #[test]
    fn cuts_inside_unanswered_calls_are_unbalanced() {
        let a = seq(1);
        let b = seq(2);
        let c = seq(3);
        let session = FakeSession::new(
            vec![a, b, c],
            0,
            HashMap::from([(a, assistant(a, 2)), (b, result(b)), (c, result(c))]),
        );
        assert!(tool_pairing_balanced_before(&session, a).unwrap());
        assert!(!tool_pairing_balanced_after(&session, a).unwrap());
        assert!(!tool_pairing_balanced_before(&session, c).unwrap());
        assert!(tool_pairing_balanced_after(&session, c).unwrap());
    }

    #[test]
    fn missing_membership_and_corrupt_tail_have_exact_errors() {
        let a = seq(1);
        let missing = seq(9);
        let session = FakeSession::new(vec![a], 0, HashMap::new());
        assert_eq!(
            tool_pairing_balanced_before(&session, a).unwrap_err(),
            ToolPairingError::MissingEvent(a)
        );

        let valid = FakeSession::new(vec![a], 0, HashMap::from([(a, assistant(a, 0))]));
        assert_eq!(
            tool_pairing_balanced_before(&valid, missing).unwrap_err(),
            ToolPairingError::SeqNotFound(missing)
        );
    }

    #[test]
    fn cache_rebuilds_on_generation_and_rejects_unmatched_result_atomically() {
        let a = seq(1);
        let b = seq(2);
        let mut session = FakeSession::new(vec![a], 0, HashMap::from([(a, assistant(a, 1))]));
        assert!(!tool_pairing_balanced_after(&session, a).unwrap());

        session.nodes.push(b);
        session.events.insert(b, result(b));
        assert!(tool_pairing_balanced_after(&session, b).unwrap());

        session.generation = 1;
        session.nodes = vec![b];
        assert_eq!(
            tool_pairing_balanced_before(&session, b).unwrap_err(),
            ToolPairingError::UnmatchedToolResult(b)
        );
    }
    #[test]
    fn repeated_free_queries_read_no_events_and_append_only_tail() {
        let a = seq(1);
        let b = seq(2);
        let mut session = FakeSession::new(vec![a], 0, HashMap::from([(a, assistant(a, 1))]));

        assert!(!tool_pairing_balanced_after(&session, a).unwrap());
        assert_eq!(session.event_reads.get(), 1);
        assert!(!tool_pairing_balanced_after(&session, a).unwrap());
        assert_eq!(session.event_reads.get(), 1);

        session.nodes.push(b);
        session.events.insert(b, result(b));
        assert!(tool_pairing_balanced_after(&session, b).unwrap());
        assert_eq!(session.event_reads.get(), 2);

        session.generation = 1;
        assert!(tool_pairing_balanced_after(&session, b).unwrap());
        assert_eq!(session.event_reads.get(), 4);
    }
}
