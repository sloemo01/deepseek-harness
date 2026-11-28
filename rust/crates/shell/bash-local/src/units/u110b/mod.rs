use dsh_shell_shell::ShellConfig;
use dsh_subprocess_subprocess::units::u111c::scrubbed_parent_env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

pub const ENV_OVERRIDES: [(&str, &str); 4] = [
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
];

pub fn default_config(cwd: PathBuf) -> ShellConfig {
    let mut env = scrubbed_parent_env();
    env.extend(ENV_OVERRIDES.map(|(key, value)| (OsString::from(key), OsString::from(value))));
    ShellConfig {
        program: "bash".into(),
        cwd,
        timeout: Duration::from_millis(120_000),
        max_timeout: Duration::from_millis(600_000),
        output_limit: 64_000,
        drain_grace: Duration::from_secs(3),
        env,
    }
}

pub use crate::local_bash;
