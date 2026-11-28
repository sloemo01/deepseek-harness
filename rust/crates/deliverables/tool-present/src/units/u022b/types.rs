//! Durable file delivery types, ported from
//! `packages/deliverables/tool-present/src/types.ts` and the filesystem /
//! agent vocabulary the tool consumes.

use dsh_core::ids::ToolCallId;
use serde::{Deserialize, Serialize};

/// A declared filesystem file whose current contents remain at its source path.
///
/// Serialized exactly as the TypeScript `PresentedFile`: `description` is
/// absent from the JSON object when the model did not supply one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentedFile {
    /// Original absolute path or path relative to the Session working directory.
    pub path: String,
    /// Optional description supplied by the model.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub description: Option<String>,
}

/// Payload of the durable `deliverables/presented` session event: declared
/// filesystem files from a successful final present result, including nested
/// calls. Field order and the `callId` camelCase key match the TypeScript
/// object literal `{ turn, callId, files }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliverablesPresented {
    pub turn: u64,
    pub call_id: ToolCallId,
    pub files: Vec<PresentedFile>,
}

/// Event type string under which deliveries are appended to the Session log.
pub const DELIVERABLES_PRESENTED_EVENT: &str = "deliverables/presented";

/// Validated model arguments of one `present` call.
///
/// Model-generated JSON is decoded by the tools pipeline against the parameter
/// schema before `execute` runs; this type is the typed shape the body
/// re-validates for count and non-empty paths exactly as the TypeScript does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentArgs {
    pub files: Vec<PresentedFile>,
}

/// Successful value of one `present` execution. Field order matches the
/// TypeScript object literal `{ turn, files }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentOutput {
    pub turn: u64,
    pub files: Vec<PresentedFile>,
}

/// Slice of the agent-side turn-boundary projection the tool reads, ported
/// from `TurnBoundaryProjection` in `packages/core/agent/src/types.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnBoundary {
    /// Sequence of the open turn's start event, or `None` when no turn is open.
    pub open_turn_start_seq: Option<u64>,
    /// Number of the latest turn started in the Session.
    pub last_turn: u64,
}

/// Whether a path entry or target is a regular file, a directory, or something
/// else. Mirrors the `type` discriminant of `FsPathInfo`/`FsInfo` in
/// `packages/fs/fs/src/types.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsEntryType {
    File,
    Directory,
    /// Only reported by `lstat`; a symlinked path is never a regular file for
    /// the purposes of the present fast-path check.
    Symlink,
    Other,
}

/// Path-level metadata without following the final symlink, a narrowing of
/// `FsPathInfo` to what the tool inspects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsPathInfo {
    pub entry_type: FsEntryType,
}

/// Target metadata, a narrowing of `FsInfo` to what the tool inspects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsInfo {
    pub entry_type: FsEntryType,
}

/// A path resolved by the filesystem backend into a stable identity, ported
/// from `FsTarget`. Consumers must not parse `target_key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsTarget {
    /// Opaque key for stale guards and target lookup.
    pub target_key: String,
    /// Path for model/UI-facing output.
    pub display_path: String,
}
