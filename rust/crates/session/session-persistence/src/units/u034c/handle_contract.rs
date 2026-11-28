//! The shared per-handle contract state machine every `SessionHandle`
//! backend composes, porting the behavioral contract documented in
//! `packages/session/session-persistence/src/handle.ts` and enforced by the
//! JSONL backend (`packages/session/session-persistence-jsonl/src/storage.ts`):
//!
//! - Every operation on a closed handle refuses with
//!   [`SessionPersistenceError::HandleClosed`], and that refusal precedes all
//!   argument validation and backend work.
//! - Mutations (`append`, `flush`) on a read handle refuse with
//!   [`SessionPersistenceError::ReadOnly`], after the closed-handle refusal.
//! - Reads never backtrack: once a read observes a prefix length, no later
//!   read on the same handle may observe fewer events — a shrink means the
//!   durable log changed underneath the handle and is reported as corruption.
//! - `close` is idempotent and uncancellable; backends use
//!   [`SessionHandleContract::begin_close`] to start the one teardown and
//!   perform their drain-through-close while the contract already reports
//!   closed to new operations.

use crate::errors::SessionPersistenceError;
use crate::traits::SessionAccess;
use dsh_core::ids::SessionId;

/// Backend-composed handle state implementing the seam's refusal ordering and
/// monotonic read watermark.
///
/// This type carries no I/O: backends own their storage and call these checks
/// at the exact points the oracle prescribes — `assert_open` first in every
/// operation, `assert_mutation` for `append`/`flush`, and `observe_read` once
/// a read's source length is known, before slicing.
#[derive(Debug)]
pub struct SessionHandleContract {
    id: SessionId,
    access: SessionAccess,
    closed: bool,
    observed_length: u64,
}

impl SessionHandleContract {
    /// Start contract state for one freshly opened handle.
    pub fn new(id: SessionId, access: SessionAccess) -> Self {
        Self {
            id,
            access,
            closed: false,
            observed_length: 0,
        }
    }

    /// The stored session this handle addresses.
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// Whether this handle may mutate the log.
    pub fn access(&self) -> SessionAccess {
        self.access
    }

    /// Whether `close` has begun. Closed-handle refusals key off this flag,
    /// mirroring the oracle's `closing !== undefined` check: a handle refuses
    /// new operations from the moment teardown starts, not when it finishes.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The largest logical log length any read on this handle has observed.
    pub fn observed_length(&self) -> u64 {
        self.observed_length
    }

    /// Refuse `operation` when the handle is closed. This refusal precedes
    /// all other validation in every handle operation.
    pub fn assert_open(&self, operation: &'static str) -> Result<(), SessionPersistenceError> {
        if self.closed {
            return Err(SessionPersistenceError::HandleClosed {
                session_id: self.id.clone(),
                operation,
            });
        }
        Ok(())
    }

    /// Refuse a mutation on a closed or read-only handle, in that order —
    /// matching the oracle, where `flush`'s serialized runner throws the
    /// closed-handle error before the access check runs.
    pub fn assert_mutation(&self, operation: &'static str) -> Result<(), SessionPersistenceError> {
        self.assert_open(operation)?;
        if self.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id.clone(),
                operation,
            });
        }
        Ok(())
    }

    /// Enforce the non-backtracking read watermark against one observed
    /// source length, then adopt it as the new watermark.
    ///
    /// A shrink means the stored log changed underneath this handle — the
    /// append-only contract was violated by an outside writer or the storage
    /// is damaged — so it surfaces as corruption with the oracle's exact
    /// diagnostic text. Callers pass the complete validated source length
    /// (before offset/length slicing), mirroring `readCurrent` in the oracle.
    pub fn observe_read(&mut self, source_len: u64) -> Result<(), SessionPersistenceError> {
        if source_len < self.observed_length {
            return Err(SessionPersistenceError::corruption(format!(
                "session \"{}\": stored log shrank below a previously observed prefix ({source_len} < {})",
                self.id.as_str(),
                self.observed_length,
            )));
        }
        self.observed_length = source_len;
        Ok(())
    }

    /// Record one read served from a retained primed prefix. Unlike
    /// [`Self::observe_read`], a primed source is fixed history owned by this
    /// handle, so it can never shrink: the watermark only advances
    /// (`Math.max` semantics, as in the oracle's `readPrimed`).
    pub fn observe_primed(&mut self, primed_len: u64) {
        self.observed_length = self.observed_length.max(primed_len);
    }

    /// Begin the one teardown. Returns `true` for the first call — the caller
    /// owns the durability drain and ownership release — and `false` for every
    /// later call, mirroring the oracle's idempotent `close` whose repeat
    /// invocations join the in-flight teardown instead of restarting it.
    pub fn begin_close(&mut self) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_refusal_precedes_read_only_refusal() {
        let mut contract = SessionHandleContract::new(SessionId::from("s1"), SessionAccess::Read);
        // Open read handle: mutation refuses as read-only.
        let err = contract.assert_mutation("append").unwrap_err();
        assert_eq!(
            err.to_string(),
            "session \"s1\": append is not available on a read handle"
        );
        // Close, then even the read-only mutation reports closed.
        assert!(contract.begin_close());
        let err = contract.assert_mutation("append").unwrap_err();
        assert_eq!(err.to_string(), "session \"s1\": append on a closed handle");
        let err = contract.assert_open("read").unwrap_err();
        assert_eq!(err.to_string(), "session \"s1\": read on a closed handle");
    }

    #[test]
    fn close_is_idempotent_with_single_owner_teardown() {
        let mut contract = SessionHandleContract::new(SessionId::from("s1"), SessionAccess::Write);
        assert!(contract.begin_close());
        assert!(!contract.begin_close());
        assert!(contract.is_closed());
    }

    #[test]
    fn write_handle_mutations_pass_and_reads_never_backtrack() {
        let mut contract = SessionHandleContract::new(SessionId::from("s1"), SessionAccess::Write);
        contract.assert_mutation("append").unwrap();
        contract.assert_mutation("flush").unwrap();

        contract.observe_read(5).unwrap();
        contract.observe_read(5).unwrap();
        contract.observe_read(7).unwrap();
        assert_eq!(contract.observed_length(), 7);

        let err = contract.observe_read(6).unwrap_err();
        assert_eq!(
            err.to_string(),
            "session \"s1\": stored log shrank below a previously observed prefix (6 < 7)"
        );
        // The watermark is unchanged by the failed observation.
        assert_eq!(contract.observed_length(), 7);
    }
}
