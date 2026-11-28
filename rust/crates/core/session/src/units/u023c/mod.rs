//! Session construction/log validation.
//!
//! Native port of `packages/core/session/src/validation.ts`.

pub mod validation;

pub use validation::{
    CheckSessionLogResult, SessionSeedMode, accept_seed_events, assert_message_event_shape,
    build_session_header, build_session_header_at, check_session_log, is_inherited_seed_marker,
    needs_inherited_seed_marker, replay_surface_event, session_header_to_value,
    snapshot_session_header, validate_inherited_cut, validate_restored_session_header,
    validate_seed_event, validate_session_log,
};
