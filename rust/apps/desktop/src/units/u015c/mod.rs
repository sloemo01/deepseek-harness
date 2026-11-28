//! Desktop shell persistence, diagnostics, environment, and trusted file-operation support.
//!
//! Migration unit `u015c`: platform-neutral behavior is implemented in Rust here;
//! Electron-only integration points are represented as narrow traits/facades for the native
//! GPUI shell adapters.

pub mod browser_guests;
pub mod core_package_set;
pub mod crash_report;
pub mod file_actions;
pub mod file_drag;
pub mod login_shell_environment;
pub mod operation_history;
pub mod operation_journal;
pub mod operation_record;
pub mod policy_test_auth;
pub mod project_manager;
pub mod settings_file;

pub use browser_guests::*;
pub use core_package_set::*;
pub use crash_report::*;
pub use file_actions::*;
pub use file_drag::*;
pub use login_shell_environment::*;
pub use operation_history::*;
pub use operation_journal::*;
pub use operation_record::*;
pub use policy_test_auth::*;
pub use project_manager::*;
pub use settings_file::*;
