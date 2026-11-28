//! Rust migration crate for `packages/session/session-persistence`.
//!
//! Provides backend-shared persistence traits, errors, revision tokens, and
//! validation contracts outside generated `units`.

pub mod units;

pub mod contract;
pub mod errors;
pub mod runtime;
pub mod traits;

pub use contract::{
    assert_contiguous, assert_stored_id, assert_version, validate_create_header,
    validate_stored_events,
};
pub use errors::{SessionLocation, SessionPersistenceError, session_format_version_refusal};
pub use runtime::{
    SessionPersistenceRuntime, SessionPersistenceRuntimeError, SessionPersistenceService,
};
pub use traits::{
    ParentForkSource, SessionAccess, SessionFormatStatus, SessionHandle, SessionHandleReadResult,
    SessionInspection, SessionPersistence, SessionPersistenceCreateOptions,
    SessionPersistenceRevision, SessionPersistenceSnapshot,
};
