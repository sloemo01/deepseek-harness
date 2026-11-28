//! Migration unit `u027c`: exact SQLite Segment store and Windows durable-namespace helpers.

pub mod lease;
pub mod sqlite;
pub mod win32;

pub use lease::{
    LEASE_FILENAME, NoopSessionLease, OwnedWriteLease, SessionLease, acquire_session_write_lease,
    encode_segment, project_dir, project_key, session_dir,
};
pub use sqlite::{
    APPLICATION_ID, BUSY_TIMEOUT_MS, COMMIT_GROUP_MAX_EVENTS, LIVE_WRITE_BATCH_MAX_DELAY_MS,
    LIVE_WRITE_BATCH_MAX_EVENTS, READ_DECODE_GROUP_FRAMES, SCHEMA_VERSION, SegmentId,
    SqliteScanResult, SqliteSessionHandle, SqliteStore, SqliteStoreOptions,
};
pub use win32::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_INVALID_NAME, ERROR_NOT_SAME_DEVICE, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION,
    MOVEFILE_WRITE_THROUGH, WAIT_OBJECT_0, WAIT_TIMEOUT, Win32Bindings, Win32ErrnoException,
    acquire_lock_handle_win32, acquire_lock_handle_win32_with, assert_directory,
    ensure_durable_directory_win32, ensure_durable_directory_win32_with, errno_code, is_eexist,
    is_enoent, lock_name_for_path, publish_new_file_win32, publish_new_file_win32_with,
    release_lock_handle_win32, release_lock_handle_win32_with, to_namespaced_path, win32_error,
};
