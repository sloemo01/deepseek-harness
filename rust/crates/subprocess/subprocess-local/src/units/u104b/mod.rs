//! Process plumbing for the local subprocess service: ordinary process launch
//! validation and termination signalling, parent-side runner invocation and
//! bootstrap state, and the one-shot Linux exec bootstrap / Windows Job runner
//! protocol owner. Ported from `spawn.ts`, `runner-launch.ts`, and
//! `spawn-runner.ts`.

pub mod runner_launch;
pub mod spawn;
pub mod spawn_runner;

pub use runner_launch::{
    RUNNER_CONTROL_ENV_PREFIXES, RunnerStdioEntry, SUBPROCESS_RUNNER_ENV, WINDOWS_RUNNER_SELECTION,
    consume_runner_selection, parse_runner_target_argv, resolve_windows_executable,
    runner_environment, runner_invocation_available, runner_stdio, target_environment,
    windows_executable_names, windows_file_name_start, windows_path_directories,
    windows_search_path_join,
};
pub use spawn::{
    MAX_TIMER_DELAY_MS, OutputMode, SpawnSpec, StdinMode, StdioSpec, SubprocessError, kill_group,
    validate_subprocess_spec,
};
pub use spawn_runner::{
    LinuxExecError, exec_linux_target, node_spawn_error, windows_spawn_error_code,
};
