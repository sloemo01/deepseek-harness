//! Migration unit `u043b`.
//!
//! Pure recorded-session filename validation and transcript/session-log normalization.

pub mod normalize;
pub mod session_files;

pub use normalize::{
    CwdPathMode, IdentityMode, NormalizeContext, NormalizeOptions, NormalizeResult,
    SessionFixtureMigrationHook, SessionSnapshotComparisonOptions, SnapshotSpillPaths,
    extract_snapshot_spill_paths, normalize_session_format_metadata, normalize_session_log,
    normalize_session_snapshot, normalize_session_snapshots, normalize_session_snapshots_with_hook,
    normalize_stdout, scrub_model_request_bulk, scrub_session_snapshot, scrub_system_prompts,
    scrub_tool_schemas, tokenize_session_fixture_cwd,
};
pub use session_files::{
    PersistedSessionFile, SessionCompression, SessionFilesResult, SessionFixtureFile,
    assert_persisted_session_version, assert_session_fixture_version,
    latest_persisted_session_paths, parse_persisted_session_filename, parse_session_fixture_name,
    persisted_session_filename, session_fixture_files, session_fixture_name, session_fixture_names,
    session_header_version, writer_snapshot_name,
};
