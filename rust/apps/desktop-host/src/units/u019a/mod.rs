//! Migration unit `u019a`: native Desktop Host child behavior.
//!
//! The unit implements private authentication receipt and validation, fatal
//! diagnostic bounding, control-message parsing, file-drag cancellation and
//! content verification, update admission, quit inspection, platform-session
//! publication state, operation-delivery bounds, Desktop CLI runtime paths, and
//! Windows console-signal mapping. Process/IPC, filesystem, account, and web
//! server effects remain at their owning integration boundaries.

pub mod authentication;
pub mod control;
pub mod fatal_diagnostic;

pub use authentication::{
    DesktopAuthenticationEndKind, DesktopAuthenticationOutcome, DesktopSecretReceiver,
    decode_base64url, is_valid_base64url_secret, validate_desktop_auth_message,
    validate_no_duplicate,
};
pub use control::{
    AgentTaskFacts, DesktopHostControlMessage, DesktopQuitInspection, DesktopUpdateTaskControl,
    FileDragRequests, JobTaskFacts, LocalDragResource, OperationDiagnosticBudget,
    PlatformSessionPublisher, UpdateTaskAction, desktop_package_manager_path,
    has_desktop_active_tasks, has_scheduled_tasks, parse_control_message, runtime_archive_path,
    sha256_hex, unavailable_quit_inspection, verified_drag_resource, windows_console_event_result,
};
pub use fatal_diagnostic::{
    MAX_FATAL_DIAGNOSTIC_CHARS, MAX_ORIGINAL_ERROR_CHARS, MAX_STARTUP_ENTRY_CHARS,
    StartupDiagnosticMetadata, format_fatal_diagnostic, render_startup_sections,
};
