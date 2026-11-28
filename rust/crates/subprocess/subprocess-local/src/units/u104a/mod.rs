//! Migration unit `u104a` for `packages/subprocess/subprocess-local`.
//!
//! Native implementation of the local provider's portable ownership and
//! protocol layer: strict Linux/Windows runner payloads and private launch
//! files, PID-reuse-fenced process-table decisions, Linux stat/syscall parsing,
//! process-tree/session projections, and shell prompt lifecycle integration.
//! Platform FFI and PTY ownership compose these primitives with the already
//! native local execution provider.

pub mod process_inspector;
pub mod runner_protocol;
pub mod shell_activity;

pub use process_inspector::{
    GroupLiveMember, ProcStat, ProcessIdentity, ProcessRow, ProcessSnapshot,
    linux_process_group_live_member, parse_proc_stat, parse_syscall, process_tree, quiescent,
};
pub use runner_protocol::{
    LinuxLaunchFiles, LinuxLaunchRequest, LinuxStartupError, SerializedRunnerError,
    WindowsRunnerResult, WindowsStartRequest, cleanup_linux_launch_files,
    consume_linux_launch_request, create_linux_launch_files, is_windows_terminate_request,
    linux_launch_files_from_locator, parse_windows_runner_result, parse_windows_start_request,
    read_linux_startup_error, serialize_runner_error, write_linux_startup_error,
};
pub use shell_activity::{
    ShellActivity, ShellLaunchSpec, TerminalActivity, TerminalActivityState,
    bash_integration_script, parse_activity_record, prepare_shell_activity, zsh_integration_script,
};
