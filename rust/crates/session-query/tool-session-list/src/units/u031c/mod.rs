//! Migration unit `u031c` for `packages/session-query/tool-session-list`.
//!
//! Implements the read-only `list_workspace` and `list_session` tool behavior:
//! exact pagination validation, Workspace membership and archive filtering,
//! subagent exclusion, live/cached metadata selection, activity ordering,
//! ECMAScript ISO timestamp formatting, model-visible JSON Schemas, output
//! rendering, and generic read-card presentation. Cross-lane service seams are
//! narrow documented facades in `facades.rs` until the owning registry,
//! Session query, projection, cache, and Cordis tool-runtime units land.

pub mod adapters;
pub mod error;
pub mod facades;
pub mod list;
pub mod pagination;
pub mod schema;
pub mod time;
pub mod tool;

pub use adapters::{CoreLiveSessionMetadata, EngineSessionQuery, RegistryProjectionCache};
pub use error::{AbortError, InvalidTimestampError, SessionListError, ToolArgsError};
pub use facades::{
    CachedListSnapshot, LiveListMetadata, LiveSessionMetadataFacade, SessionListMetadata,
    SessionListServices, SessionProjectionCacheFacade, SessionQueryFacade, WorkspaceListRecord,
    WorkspaceRegistryFacade,
};
pub use list::{SessionListItem, WorkspaceListItem, list_sessions, list_workspaces};
pub use pagination::{
    DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, PageInput, ResolvedPage, SessionListInput, resolve_page,
};
pub use schema::{
    INJECT, LIST_SESSION_DESCRIPTION, LIST_WORKSPACE_DESCRIPTION, PLUGIN_NAME,
    session_output_schema, session_parameters_schema, validate_session_arguments,
    validate_workspace_arguments, workspace_output_schema, workspace_parameters_schema,
};
pub use time::{format_iso8601_millis, format_iso8601_time_millis};
pub use tool::{ContentBlock, SessionListRuntime, SessionListTool, SessionListToolKind};
