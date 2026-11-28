use dsh_sandbox_sandbox::units::u110b::{ConfinedArgv, Policy, SandboxProvider};
use dsh_shell_pwsh_local::units::u108c::{PwshExecutor, Spec};
use dsh_shell_shell::{ShellConfig, ShellRequest};
use dsh_subprocess_subprocess::{ExecutionProvider, RunningProcess};
use std::{io, sync::Arc};

pub struct SandboxedPwsh {
    local: PwshExecutor,
    policy: Policy,
    sandbox: Arc<dyn SandboxProvider>,
    subprocess: Arc<dyn ExecutionProvider>,
}

impl SandboxedPwsh {
    pub fn new(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn SandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self {
            local: PwshExecutor::new(config, subprocess.clone()),
            policy,
            sandbox,
            subprocess,
        }
    }

    pub fn resolve(&self, request: ShellRequest) -> io::Result<Spec> {
        self.local.resolve(request)
    }

    pub fn execute(&self, spec: Spec) -> io::Result<(Box<dyn RunningProcess>, ConfinedArgv)> {
        if spec
            .sandbox_policy
            .as_deref()
            .is_some_and(|mode| mode != self.policy.mode.as_str())
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "sandbox policy does not match the approved execution",
            ));
        }
        let mut spawn = spec.into_spawn()?;
        let confined = self
            .sandbox
            .confine(
                std::iter::once(spawn.program).chain(spawn.args).collect(),
                &self.policy,
            )
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        let mut argv = confined.argv.iter().cloned();
        spawn.program = argv
            .next()
            .ok_or_else(|| io::Error::other("sandbox returned empty argv"))?;
        spawn.args = argv.collect();
        Ok((self.subprocess.spawn(spawn)?, confined))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_sandbox_sandbox::units::u110b::{SandboxError, SandboxMode};
    use dsh_shell_pwsh_local::units::u108c::default_config;
    use dsh_subprocess_subprocess::SpawnSpec;
    use std::ffi::OsString;

    struct Unavailable;
    impl SandboxProvider for Unavailable {
        fn confine(
            &self,
            argv: Vec<OsString>,
            policy: &Policy,
        ) -> Result<ConfinedArgv, SandboxError> {
            assert!(argv.contains(&"-NonInteractive".into()));
            Err(SandboxError::Unavailable {
                mode: policy.mode.as_str(),
            })
        }
    }
    impl ExecutionProvider for Unavailable {
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            panic!("must not launch without confinement")
        }
    }

    #[test]
    fn sandbox_setup_errors_never_fall_back_to_unconfined_launch() {
        let config = default_config("workspace".into(), None);
        let policy = Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: config.cwd.clone(),
            additional_writable_roots: Vec::new(),
        };
        let executor =
            SandboxedPwsh::new(config, policy, Arc::new(Unavailable), Arc::new(Unavailable));
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        assert_eq!(
            executor.execute(spec).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
