use dsh_subprocess_subprocess::{CancellationToken, ExecutionProvider, RunningProcess, SpawnSpec};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ShellConfig {
    pub program: OsString,
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub max_timeout: Duration,
    pub output_limit: usize,
    pub drain_grace: Duration,
    /// Explicit base environment, with no ambient credentials.
    pub env: BTreeMap<OsString, OsString>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExpiryPolicy {
    #[default]
    Kill,
    None,
}

#[derive(Debug, Default)]
pub struct ShellRequest {
    pub command: String,
    pub cwd: Option<PathBuf>,
    pub timeout: Option<Duration>,
    pub on_expiry: ExpiryPolicy,
    pub stdout_limit: Option<usize>,
    pub stdin: Option<Vec<u8>>,
    pub env: BTreeMap<OsString, Option<OsString>>,
    pub cancellation: CancellationToken,
    /// When present, execution must go through a sandbox provider.
    pub sandbox_policy: Option<String>,
}

#[derive(Debug)]
pub struct ShellSpec {
    spawn: SpawnSpec,
    on_expiry: ExpiryPolicy,
    timeout: Duration,
    sandbox_policy: Option<String>,
}

impl ShellSpec {
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// Implementors must enforce the named policy or reject the launch.
pub trait SandboxProvider: Send + Sync {
    fn spawn_confined(&self, policy: &str, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>>;
}

pub struct ShellExecutor {
    config: ShellConfig,
    local: Arc<dyn ExecutionProvider>,
    sandbox: Option<Arc<dyn SandboxProvider>>,
}

impl ShellExecutor {
    pub fn new(
        config: ShellConfig,
        local: Arc<dyn ExecutionProvider>,
        sandbox: Option<Arc<dyn SandboxProvider>>,
    ) -> Self {
        Self {
            config,
            local,
            sandbox,
        }
    }

    pub fn resolve(&self, request: ShellRequest) -> io::Result<ShellSpec> {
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
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "shell time and output limits must be positive",
            ));
        }
        let mut env = config.env.clone();
        for (key, value) in request.env {
            if let Some(value) = value {
                env.insert(key, value);
            } else {
                env.remove(&key);
            }
        }
        Ok(ShellSpec {
            spawn: SpawnSpec {
                program: config.program.clone(),
                args: vec!["-c".into(), request.command.into()],
                cwd: request.cwd.unwrap_or_else(|| config.cwd.clone()),
                env,
                stdin: request.stdin,
                stdout_limit,
                stderr_limit: config.output_limit,
                drain_grace: config.drain_grace,
                cancellation: request.cancellation,
                deadline: None,
            },
            on_expiry: request.on_expiry,
            timeout,
            sandbox_policy: request.sandbox_policy,
        })
    }

    pub fn execute(&self, mut spec: ShellSpec) -> io::Result<Box<dyn RunningProcess>> {
        if spec.on_expiry == ExpiryPolicy::Kill {
            spec.spawn.deadline =
                Some(Instant::now().checked_add(spec.timeout).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "shell deadline overflow")
                })?);
        }
        match spec.sandbox_policy {
            Some(policy) => self
                .sandbox
                .as_ref()
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "shell sandbox provider unavailable",
                    )
                })?
                .spawn_confined(&policy, spec.spawn),
            None => self.local.spawn(spec.spawn),
        }
    }
}
