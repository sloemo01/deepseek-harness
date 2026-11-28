use super::resolve::resolve_current_pwsh_path;
use super::{ENCODING_PREAMBLE, ENV_OVERRIDES};
use dsh_shell_shell::{ExpiryPolicy, ShellConfig, ShellRequest};
use dsh_subprocess_subprocess::units::u111c::{merge_child_env, scrubbed_parent_env};
use dsh_subprocess_subprocess::{ExecutionProvider, RunningProcess, SpawnSpec};
use std::{
    ffi::{OsStr, OsString},
    io,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// Compatibility constructor for the lower-level shell executor vocabulary
/// already used by neighboring Rust migration units.
pub fn default_config(cwd: PathBuf, executable: Option<&OsStr>) -> ShellConfig {
    ShellConfig {
        program: executable.filter(|value| !value.is_empty()).map_or_else(
            || OsString::from(resolve_current_pwsh_path(None)),
            OsStr::to_os_string,
        ),
        cwd,
        timeout: Duration::from_secs(120),
        max_timeout: Duration::from_secs(600),
        output_limit: 64_000,
        drain_grace: Duration::from_secs(3),
        env: scrubbed_parent_env(),
    }
}

pub struct Spec {
    spawn: SpawnSpec,
    timeout: Duration,
    expiry: ExpiryPolicy,
    pub sandbox_policy: Option<String>,
}

impl Spec {
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn into_spawn(self) -> io::Result<SpawnSpec> {
        let mut spawn = self.spawn;
        if self.expiry == ExpiryPolicy::Kill {
            spawn.deadline = Some(
                Instant::now()
                    .checked_add(self.timeout)
                    .ok_or_else(|| invalid("shell deadline overflow"))?,
            );
        }
        Ok(spawn)
    }
}

pub struct PwshExecutor {
    config: ShellConfig,
    subprocess: Arc<dyn ExecutionProvider>,
}

impl PwshExecutor {
    pub fn new(config: ShellConfig, subprocess: Arc<dyn ExecutionProvider>) -> Self {
        Self { config, subprocess }
    }

    pub fn resolve(&self, request: ShellRequest) -> io::Result<Spec> {
        let config = &self.config;
        let timeout = request
            .timeout
            .unwrap_or(config.timeout)
            .min(config.max_timeout);
        let stdout_limit = request.stdout_limit.unwrap_or(config.output_limit);
        if timeout.is_zero()
            || config.drain_grace.is_zero()
            || stdout_limit == 0
            || config.output_limit == 0
        {
            return Err(invalid("shell time and output limits must be positive"));
        }
        let env = merge_child_env(
            config.env.clone(),
            ENV_OVERRIDES.map(|(key, value)| (key.into(), Some(value.into()))),
        );
        let args = vec![
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            format!("{ENCODING_PREAMBLE}{}", request.command).into(),
        ];
        Ok(Spec {
            spawn: SpawnSpec {
                program: config.program.clone(),
                args,
                cwd: request.cwd.unwrap_or_else(|| config.cwd.clone()),
                env: merge_child_env(env, request.env),
                stdin: request.stdin,
                stdout_limit,
                stderr_limit: config.output_limit,
                drain_grace: config.drain_grace,
                cancellation: request.cancellation,
                deadline: None,
            },
            timeout,
            expiry: request.on_expiry,
            sandbox_policy: request.sandbox_policy,
        })
    }

    pub fn execute(&self, spec: Spec) -> io::Result<Box<dyn RunningProcess>> {
        if spec.sandbox_policy.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "shell sandbox provider unavailable",
            ));
        }
        self.subprocess.spawn(spec.into_spawn()?)
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct NeverSpawn;
    impl ExecutionProvider for NeverSpawn {
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            panic!("no process should start")
        }
    }

    #[test]
    fn resolves_argv_limits_and_policy_before_launch() {
        let config = default_config("workspace".into(), Some(OsStr::new("explicit")));
        let executor = PwshExecutor::new(config, Arc::new(NeverSpawn));
        let spec = executor
            .resolve(ShellRequest {
                command: "echo café".into(),
                timeout: Some(Duration::from_secs(601)),
                on_expiry: ExpiryPolicy::None,
                stdout_limit: Some(42),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(spec.timeout(), Duration::from_secs(600));
        let spawn = spec.into_spawn().unwrap();
        assert_eq!(
            spawn.args[4],
            OsString::from(format!("{ENCODING_PREAMBLE}echo café"))
        );
        assert_eq!(spawn.stdout_limit, 42);
        assert!(spawn.deadline.is_none());
        assert!(
            executor
                .resolve(ShellRequest {
                    stdout_limit: Some(0),
                    ..Default::default()
                })
                .is_err()
        );
        let spec = executor
            .resolve(ShellRequest {
                sandbox_policy: Some("workspace-write".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            executor.execute(spec).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
