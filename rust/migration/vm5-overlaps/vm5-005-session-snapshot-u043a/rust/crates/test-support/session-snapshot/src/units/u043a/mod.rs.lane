//! Migration unit `u043a`: session-snapshot harness, manifest, identity,
//! workspace, launcher, and fixture-suite behavior.
//!
//! Ported from the assigned files in `packages/test-support/session-snapshot/src`.

pub mod harness;
pub mod identity;
pub mod launcher;
pub mod manifest;
pub mod normalize_internal;
pub mod suite;
pub mod workspace;

pub use harness::{
    HarvestedLog, InputScript, InputStep, PermissionAnswer, PrepareWorkspace,
    REPLAY_CREDENTIAL_ENV, RunOptions, RunResult, SnapshotMode, run_scenario, snapshot_spill_root,
};
pub use identity::{redact_session_snapshot_ids, redact_session_snapshot_ids_unchecked};
pub use launcher::{
    AcpTestClient, AcpTestLaunchOptions, AgentUnderTest, LaunchedAcpTestAgent, PermissionHandler,
    launch_acp_test_agent, materialize_profile_patch,
};
pub use manifest::{
    SnapshotHeaderManifest, SnapshotInputAttachment, SnapshotInputManifest, SnapshotManifest,
    SnapshotManifestError, SnapshotPermission, SnapshotPlatform, SnapshotProfile,
    SnapshotRecording, SnapshotReplayManifest, SnapshotSessionFormatCoverage,
    SnapshotSessionFormatManifest, SnapshotSessionReference, SnapshotSessionWriteMode,
    SnapshotWorkspaceManifest, SnapshotWorkspaceParent, parse_snapshot_manifest,
    parse_snapshot_manifest_default, writes_current_session_fixtures,
};
pub use suite::*;
pub use workspace::{
    CaptureWorkspaceSnapshotOptions, EMPTY_WORKSPACE_MARKER, WorkspaceSnapshotEntry,
    capture_expected_workspace_snapshot, capture_workspace_snapshot,
};
