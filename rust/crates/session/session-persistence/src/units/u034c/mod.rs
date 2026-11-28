//! Migration unit `u034c`: the provider-neutral Session persistence seam.
//!
//! Ports `packages/session/session-persistence/src/`:
//!
//! - `errors.ts` — stable backend-shared failures and the direction-aware
//!   format-version refusal (crate support module [`crate::errors`],
//!   re-exported here).
//! - `revision.ts` — the opaque backend revision token (crate support module
//!   [`crate::traits`], re-exported here).
//! - `handle.ts` — the per-session handle contract. The trait lives in
//!   [`crate::traits`]; this unit adds [`SessionHandleContract`], the shared
//!   state machine every backend composes to satisfy the contract identically
//!   (closed-handle refusal precedence, read-only mutation refusal, and the
//!   monotonic non-backtracking read watermark).
//! - `index.ts` — the `SessionPersistence` service trait, snapshot/metadata
//!   vocabulary (crate support, re-exported here).
//! - `storage-contract.ts` — version gate, fail-closed event vocabulary, and
//!   contiguity checks (crate support module [`crate::contract`], re-exported
//!   here), plus the append/create materialization validators implemented in
//!   [`materialize`].

pub mod handle_contract;
pub mod json_snapshot;
pub mod materialize;

pub use handle_contract::SessionHandleContract;
pub use json_snapshot::{is_lossless_json_value, snapshot_json_value};
pub use materialize::{materialize_append_batch, materialize_create_header};

// Oracle-surface re-exports so consumers of the unit reach the complete
// `packages/session/session-persistence` port through one module. The
// implementations are shared crate support owned outside this unit.
pub use crate::contract::{
    assert_contiguous, assert_stored_id, assert_version, validate_create_header,
    validate_stored_events,
};
pub use crate::errors::{SessionLocation, SessionPersistenceError, session_format_version_refusal};
pub use crate::traits::{
    ParentForkSource, SessionAccess, SessionFormatStatus, SessionHandle, SessionHandleReadResult,
    SessionInspection, SessionPersistence, SessionPersistenceCreateOptions,
    SessionPersistenceRevision, SessionPersistenceSnapshot,
};

/// Logical Session header paired with its exact inherited cut, mirroring
/// `SessionStorageMetadata` in `index.ts`. The type is defined by `dsh-core`
/// beside the header it pairs with; re-exported here because the persistence
/// oracle surface names it.
pub use dsh_core::session_header::SessionStorageMetadata;

/// Process-local instance identity of a persistence service, mirroring the
/// `identity` symbol on the TypeScript `SessionPersistence` service: stable
/// for one backing instance, distinct after service replacement.
///
/// The Rust seam uses trait objects rather than a Service base class, so the
/// identity is the backing instance's address. Consumers must not persist it.
pub fn persistence_identity(persistence: &dyn SessionPersistence) -> usize {
    std::ptr::from_ref(persistence).cast::<()>() as usize
}
