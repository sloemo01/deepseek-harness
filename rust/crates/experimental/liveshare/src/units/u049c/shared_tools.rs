//! The tool surface a shared Session and its fork children may use.
//!
//! Migration of `host/shared-tools.ts`. The canonical translation lives in
//! `crate::units::u049d::shared_tools` because that unit's enforcement machinery reads the same
//! table; this module re-exports it so the tool surface reads as one API.

pub use crate::units::u049d::shared_tools::{
    RUN_CODE_NAME, SHARED_TOOL_PROFILES, SharedEditArguments, SharedToolCall, SharedToolCallKind,
    SharedToolPaths, SharedToolProfile, SharedToolTier, describe_shared_tool,
    rewrite_shared_tool_call, shared_edit_arguments, shared_tool_call, shared_tool_names,
    shared_tool_profile, with_default_search_root,
};
