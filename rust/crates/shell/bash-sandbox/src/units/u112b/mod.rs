use dsh_sandbox_sandbox::units::u110b::{Policy, SandboxProvider as ArgvSandbox};
use dsh_shell_shell::{SandboxProvider, ShellConfig, ShellExecutor};
use dsh_subprocess_subprocess::{ExecutionProvider, RunningProcess, SpawnSpec};
use std::io;
use std::sync::Arc;

struct ConfinedShell {
    policy: Policy,
    sandbox: Arc<dyn ArgvSandbox>,
    subprocess: Arc<dyn ExecutionProvider>,
}

impl SandboxProvider for ConfinedShell {
    fn spawn_confined(
        &self,
        policy: &str,
        mut spec: SpawnSpec,
    ) -> io::Result<Box<dyn RunningProcess>> {
        if policy != self.policy.mode.as_str() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "sandbox policy does not match the approved execution",
            ));
        }
        let argv = std::iter::once(spec.program).chain(spec.args).collect();
        let confined = self
            .sandbox
            .confine(argv, &self.policy)
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        let mut argv = confined.argv.into_iter();
        spec.program = argv
            .next()
            .ok_or_else(|| io::Error::other("sandbox returned empty argv"))?;
        spec.args = argv.collect();
        self.subprocess.spawn(spec)
    }
}

impl ExecutionProvider for ConfinedShell {
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
        self.spawn_confined(self.policy.mode.as_str(), spec)
    }
}

/// Apply one trusted policy to every command, including requests without a policy selector.
pub fn sandboxed_bash(
    config: ShellConfig,
    policy: Policy,
    sandbox: Arc<dyn ArgvSandbox>,
    subprocess: Arc<dyn ExecutionProvider>,
) -> ShellExecutor {
    let executor = Arc::new(ConfinedShell {
        policy,
        sandbox,
        subprocess,
    });
    ShellExecutor::new(config, executor.clone(), Some(executor))
}
