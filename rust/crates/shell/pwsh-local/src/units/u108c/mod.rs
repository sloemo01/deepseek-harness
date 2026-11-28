//! Rust port of `packages/shell/pwsh-local` (unit `u108c`).
//!
//! The module carries two surfaces during the migration:
//!
//! - [`PwshLocalExecutor`], the behavior-complete PowerShell executor seam with
//!   volatile configuration, exact argv construction, deadline/cancellation
//!   classification, incremental output reads, and spill-backed collection.
//! - [`PwshExecutor`], the smaller compatibility vocabulary neighboring Rust
//!   migration units already consume while the shared shell crates are being
//!   integrated.

mod collector;
mod compat;
mod config;
mod execution;
mod resolve;

pub use collector::{CollectedOutput, CollectedRead, OutputCollector};
pub use compat::{PwshExecutor, Spec, default_config};
pub use config::{
    Config, DEFAULT_GRACE_MS, DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_MAX_SPILL_BYTES,
    DEFAULT_MAX_TIMEOUT_MS, DEFAULT_TIMEOUT_MS, MAX_TIMER_DELAY_MS, Volatile,
    assert_positive_finite, assert_serviceable_pwsh_config, clamp_timeout,
};
pub use execution::{
    Environment, ProcessDone, ProcessDoneHook, PwshLocalExecutor, SandboxEnforcement,
    SandboxExecutionPolicy, SandboxMode, ShellExecRequest, ShellExecSpec, ShellExecution,
    ShellExecutionError, ShellExpiryPolicy, ShellObservedStreams, ShellProcessRead,
    ShellProcessStatus, ShellRunResult, ShellSandboxInfo, SubprocessOutputReader,
};
pub use resolve::{
    ProcessEnvironment, candidate_pwsh_paths, current_platform, current_process_environment,
    resolve_current_pwsh_path, resolve_pwsh_path,
};

/// Model-friendly environment overrides for PowerShell: disable colors and
/// pagers that would garble tool output. `TERM=dumb` is POSIX-only and is
/// deliberately absent.
pub const ENV_OVERRIDES: [(&str, &str); 3] =
    [("NO_COLOR", "1"), ("PAGER", "cat"), ("GIT_PAGER", "cat")];

/// UTF-8 output pinning prepended to every command. The statements ride on
/// line 1 after `; ` separators so PowerShell error line numbers stay accurate.
pub const ENCODING_PREAMBLE: &str = "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); $OutputEncoding = [System.Text.UTF8Encoding]::new($false); ";
