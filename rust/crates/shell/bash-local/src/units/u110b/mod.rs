mod config;
mod executor;
mod process;
mod types;

pub use config::{
    BashError, Config, DEFAULT_GRACE_MS, DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_MAX_SPILL_BYTES,
    DEFAULT_MAX_TIMEOUT_MS, DEFAULT_TIMEOUT_MS, MAX_TIMER_DELAY_MS, Volatile,
    assert_positive_finite, assert_serviceable_bash_config, clamp_timeout,
};
pub use executor::{
    LocalBashExecutor, ShellExecution, ShellObservedStreams, ShellSettlementHook, final_output,
};
pub use process::{
    BashSpawnSpec, BashSubprocessProvider, DoneFuture, LocalSubprocessProvider, OutputReader,
    SubprocessHandle,
};
pub use types::{
    CollectedOutput, ENV_OVERRIDES, Environment, OutputRead, ShellExecRequest, ShellExecSpec,
    ShellExpiryPolicy, ShellProcessRead, ShellProcessStatus, ShellRunResult, SubprocessOutcome,
};

use dsh_shell_shell::ShellConfig;
use dsh_subprocess_subprocess::units::u111c::scrubbed_parent_env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// Compatibility constructor for the crate's existing simplified shell seam.
/// The behavior-complete native executor is `LocalBashExecutor`; this helper
/// preserves the already-integrated `local_bash` surface used by adjacent
/// migration units.
pub fn default_config(cwd: PathBuf) -> ShellConfig {
    let mut env = scrubbed_parent_env();
    env.extend(ENV_OVERRIDES.map(|(key, value)| (OsString::from(key), OsString::from(value))));
    ShellConfig {
        program: "bash".into(),
        cwd,
        timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS as u64),
        max_timeout: Duration::from_millis(DEFAULT_MAX_TIMEOUT_MS as u64),
        output_limit: DEFAULT_MAX_OUTPUT_BYTES as usize,
        drain_grace: Duration::from_millis(DEFAULT_GRACE_MS as u64),
        env,
    }
}

pub use crate::local_bash;
