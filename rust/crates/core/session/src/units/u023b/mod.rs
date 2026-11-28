//! Session surface, tool-history, and core session vocabulary.
//!
//! Native port of `packages/core/session/src/{types,surface,tool-history}.ts`.

pub mod surface;
pub mod tool_history;
pub mod types;

pub use surface::{
    IntoMessageProjectionRegistry, MESSAGE_PROJECTION_EVENT_TYPES, Message, PreparedSurfaceBatch,
    ProjectedMessages, SessionMessageProjection, SessionMessageProjectionContext,
    SharedMessageProjection, SharedMessageProjectionRegistry, SharedSessionLog,
    SurfaceFoldReplacement, SurfaceFoldResult, SurfaceManager, SystemSurfaceNode,
    derive_event_message, derive_messages, fold_surface, is_append_surface_event,
    is_replacement_surface_event, is_surface_eligible_type, is_surface_event,
    shared_message_projections, shared_session_log, validate_session_event_data,
    validate_surface_metadata,
};
pub use tool_history::{ToolHistory, ToolHistoryProjection, ToolHistoryUpdate};
pub use types::*;
