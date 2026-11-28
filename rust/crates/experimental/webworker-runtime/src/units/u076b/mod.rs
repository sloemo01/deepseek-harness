//! Migration unit `u076b`: webworker runtime compatibility surfaces.
//!
//! The modules preserve the externally visible contracts of the assigned
//! TypeScript oracle files while keeping browser/DOM-specific effects behind
//! platform-neutral native state and callbacks.

pub mod client;
pub mod error;
pub mod layout;
pub mod node;
pub mod polyfill;
pub mod process_table;
pub mod protocol;
pub mod shell;
pub mod storage;

pub use client::{
    IndexInjection, IndexInjectionPage, IndexInjectionPlacement, ScriptLoader,
    TEXT_VIEWER_CLOSE_COPY, TEXT_VIEWER_STYLE, TextViewerState, apply_index_injections,
    close_text_viewer, show_text_viewer, text_viewer_state,
};
pub use error::{
    FEATURE_UNAVAILABLE_ON_PLATFORM, NodeError, abort_error, assert_ok, js_truthy,
    not_available_error, not_implemented_fail, unavailable,
};
pub use layout::*;
pub use node::external::REPLACED_EXTERNAL_PACKAGES;
pub use process_table::{
    ProcessSignal, RunningProcess, WorkerProcessEntry, process_alive, register_process,
    release_process, signal_process,
};
pub use protocol::{
    FilesystemFailure, FilesystemOperation, FromProcessFrame, ShellOutputStream, ToProcessFrame,
    is_shell_start_frame, parse_shell_start_frame,
};
pub use storage::{ActiveVfs, mount_memory_vfs, require_active_vfs, set_active_vfs};
