//! Rust migration of `packages/session-query/session-query` (`u026b`).
//!
//! This unit owns logical session metadata, semantic extraction/filtering,
//! positional surface projection, lineage/event tracing, and live-preferred
//! corpus resolution.  Durable encoding, write ownership, live event emission,
//! the native UI host, and HTTP routing remain in their owning migration lanes;
//! they connect through the narrow persistence/live-store traits declared in
//! `corpus` and `cold_read`.

pub mod cold_read;
pub mod config;
pub mod core_adapters;
pub mod corpus;
pub mod cursor;
pub mod documents;
pub mod extraction;
pub mod filters;
pub mod index;
pub mod observation;
pub mod sources;
pub mod surface;
pub mod tracing;
pub mod types;

pub use cold_read::{
    ColdSessionLog, SessionColdPersistence, SessionHandleReadResult, SessionReadHandle,
    interrupted_turn_closers, read_cold_session_log,
};
pub use config::*;
pub use core_adapters::{
    CoreLiveSessionStore, live_session_snapshot, query_session_event, query_session_header,
};
pub use corpus::{
    LiveSessionSnapshot, LiveSessionStore, LogicalSession, MemoryLiveSessionStore, SessionCorpus,
    SessionPersistenceSnapshot, SessionQueryPersistence,
};
pub use cursor::SessionSearchCursor;
pub use documents::{build_session_event_records, build_session_event_search_documents};
pub use extraction::extract_session_event_text;
pub use filters::{
    compile_session_text_filter, filter_session_event_documents, filter_session_results,
    materialize_session_event_result_filters, materialize_session_result_filters,
    text_filter_matches,
};
pub use index::{
    SessionQueryEngine, apply_session_list_metadata, fold_session_list_metadata, fold_session_title,
};
pub use observation::{SessionObservation, SessionObservationOptions, SessionObservationReader};
pub use sources::assert_session_headers_compatible;
pub use surface::{SurfaceFoldReplacement, SurfaceFoldResult, fold_surface};
pub use tracing::{current_surface_events, event_records, trace_event, trace_session};
pub use types::*;
