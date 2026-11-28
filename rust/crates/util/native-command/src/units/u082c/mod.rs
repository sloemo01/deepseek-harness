//! Rust port of `packages/util/native-command` (unit `u082c`).
//!
//! Shell-free host command execution, host-desktop path opening, file-manager
//! reveal, and native file-association discovery/invocation. The public
//! behavior mirrors the TypeScript package: commands receive argv arrays rather
//! than shell strings, cancellation terminates child processes, Windows shell
//! handoff accepts Explorer's delegated exit code 1, WSL paths are translated
//! for the Windows desktop, and association metadata is validated before use.

pub mod desktop_entry;
pub mod file_applications;
pub mod file_applications_linux;
pub mod file_applications_windows;
pub mod host_environment;
pub mod path_opener;
pub mod runner;
pub mod types;

pub use desktop_entry::{
    DesktopIcon, desktop_application_icon, desktop_data_directories, desktop_entry_fields,
};
pub use file_applications::{native_file_applications, open_native_file_application};
pub use file_applications_linux::linux_file_applications;
pub use file_applications_windows::windows_file_applications;
pub use host_environment::{HostEnvironmentFacts, is_wsl};
pub use path_opener::{
    NativeFileManager, PathOpenerInternals, PathOpenerRunner, can_open_native_path,
    native_file_manager, open_native_associated_path, open_native_path, open_native_text_file,
    reveal_native_path,
};
pub use runner::{
    CommandOutput, NativeCommandError, NativeCommandErrorCode, NativeCommandRunner,
    NativeCommandSignal, TokioNativeCommandRunner, WindowVisibility, run_native_command,
};
pub use types::{NativeFileApplication, ProcessEnv, parse_native_file_applications};
