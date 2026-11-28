//! Rust implementation of `packages/deliverables/workspace-changes`.
//!
//! The unit keeps the migration-owned implementation behind one module boundary:
//! capture, comparison, git snapshot, numstat, path, and public wire/persistence
//! types mirror the TypeScript package. Host/plugin integration is represented
//! by the recorder-facing types and documented in the crate integration notes.

pub mod capture;
pub mod compare;
pub mod git;
pub mod numstat;
pub mod paths;
pub mod plugin;
pub mod recorder;
pub mod types;

pub use capture::{Capture, capture_file, same_capture};
pub use compare::{Comparison, compare_text};
pub use git::{
    Cancellation, GitError, GitLimits, GitRunOptions, GitRunResult, GitRunner, GitWorkspace,
    TreeBlob, blob_text, diff_trees, gitlink_paths, ignored_paths, locate_git_workspace,
    snapshot_tree, tree_blob,
};
pub use numstat::{NumstatEntry, parse_numstat};
pub use paths::{
    canonical_path, compare_display, display_path_of, durable_path_of, is_inside,
    is_temporary_path, relative_path, temporary_roots, temporary_roots_default, to_posix,
};
pub use plugin::{
    Config, INJECT, PLUGIN_NAME, PluginLocaleMeta, SessionHeaderFacts, WorkspaceChanges,
    WorkspaceChangesRegistry, apply, apply_with_git, eligible, git_runner, locale_meta,
    resolve_executable, resolve_git, validate_config,
};
pub use recorder::{
    GitResolver, GitSource, RecorderEnvironment, RecorderError, TurnRecorder,
    WorkspaceChangeEmitter,
};
pub use types::{
    WORKSPACE_CHANGES_EVENT, WorkspaceChangedFile, WorkspaceChangesEventData,
    WorkspaceChangesSummary, WorkspaceDiffHunk, WorkspaceFileDiff, WorkspaceSnapshot,
};
