//! Migration unit `u010b` for `packages/api/session-controller`.
//!
//! This unit owns the Session Controller's client contract helpers, retention
//! accounting, continuation projection, archived-lineage admission test,
//! media/file reference endpoints, assistant-stream subscription machinery,
//! and Web follow aggregation. Host integration crates adapt their Cordis,
//! filesystem, and Typert services to the narrow traits defined here; the
//! behavior inside those boundaries is native Rust and preserves the oracle's
//! wire shapes and edge cases.

pub mod archived_session_gate;
pub mod assistant_streams;
pub mod baseline;
pub mod bundle;
pub mod continuation;
pub mod directories;
pub mod facets;
pub mod file_references;
pub mod history_records;
pub mod lineage;
pub mod media_references;
pub mod notifier;
pub mod pages;
pub mod remote_events;
pub mod remotes;
pub mod scope;
pub mod session_resource;
pub mod snapshot;
pub mod time_zone;
pub mod web_controller;
pub mod wire_event;

pub use archived_session_gate::{ArchivedSessionGate, under_archived_session};
pub use baseline::merge_ordered_baseline;
pub use continuation::{ContinuationState, continuation_projection};
pub use directories::{select_session_directory, session_directory};
pub use facets::{EMPTY_RETAIN_INFO, RetainedUse, SessionRetainInfo, held_facets, shift_retention};
pub use lineage::{SessionListEntry, TitledSessionSummary, flatten_lineage};
pub use media_references::{MediaRequest, MediaResponse, serve_file};
pub use notifier::Notifier;
pub use pages::{PageRule, is_durable_entry, tail_page_start};
pub use scope::{
    AgentScopeHandle, ScopeContext, ScopeIdentity, create_scope, scope_identity_of, scope_of,
};
pub use session_resource::{TypertResourceResolveInput, resolve_session_resource};
pub use snapshot::*;
pub use time_zone::resolved_client_time_zone;
pub use web_controller::WebController;
pub use wire_event::assert_session_wire_event;
