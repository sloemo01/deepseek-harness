//! Rust migration crate for `packages/core/session`.
//!
//! Re-exports the shared Session v4 vocabulary, header/event validation,
//! ordering checks, and lossless `seq_ranges` codec from `dsh-core` while
//! preserving generated migration `units`.

pub mod units;

pub use dsh_core::events::{
    AgentCancelCause, EventEnvelope, EventError, KNOWN_SESSION_EVENT_TYPES, Message, MessageRole,
    SESSION_EVENT_TOPIC, SESSION_FORMAT_VERSION, StepBoundary, SurfaceOp, ToolCallEvent,
    is_experimental_plugin_event_type, is_known_session_event_type, is_surface_event_type,
    validate_event_sequence, validate_v4_row_admission,
};
pub use dsh_core::ids::{
    MAX_SAFE_INTEGER, SessionId, SessionLogOffset, SessionSeq, SessionSeqCursor,
};
pub use dsh_core::seq_ranges::{EncodedSeq, SeqRangeError, decode_seq_ranges, encode_seq_ranges};
pub use dsh_core::session_header::{
    InheritedCutError, RETIRED_HEADER_FIELDS, SessionHeader, SessionHeaderError, SessionOrigin,
    SessionSeedEventState, SessionStorageMetadata, find_inherited_event_count,
    is_absolute_session_path, is_inherited_seed_marker, needs_inherited_seed_marker,
    validate_inherited_cut, validate_session_header_value,
};
