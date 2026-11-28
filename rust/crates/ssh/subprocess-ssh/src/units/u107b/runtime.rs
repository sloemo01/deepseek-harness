use dsh_prelude::serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};

use super::process::StreamTracker;
use super::process::{
    RemoteProcessInner, close_process_streams, process_done, process_streams_closed,
    terminate_process, wait_process_exit,
};
use super::signal::tokio_spawn;
use super::terminal::{self, TerminalInner};
use super::{
    AbortSignal, Error, RemoteProcess, Result, SshConnection, SubprocessSpawnSpec,
    SubprocessTerminalEnvironment, SubprocessTerminalSpawnSpec, TerminalHandle, parse_remote_path,
    parse_terminal_environment,
};

/// SSH-backed subprocess runtime. Ordinary process handles are returned while
/// allocation continues; terminal allocation remains asynchronous; provider
/// disposal joins every live or still-allocating remote owner before settling.
pub struct SshSubprocessRuntime {
    ssh: Arc<dyn SshConnection>,
    lifetime: AbortSignal,
    live: Mutex<Vec<Weak<RemoteProcessInner>>>,
    terminals: Mutex<Vec<Weak<TerminalInner>>>,
    terminal_allocations: StreamTracker,
    allocation_cleanup_errors: Mutex<Vec<Error>>,
}

impl SshSubprocessRuntime {
    pub fn new(ssh: Arc<dyn SshConnection>) -> Arc<Self> {
        Arc::new(Self {
            ssh,
            lifetime: AbortSignal::new(),
            live: Mutex::new(Vec::new()),
            terminals: Mutex::new(Vec::new()),
            terminal_allocations: StreamTracker::new(0),
            allocation_cleanup_errors: Mutex::new(Vec::new()),
        })
    }

    pub async fn resolve_executable(
        &self,
        command: &str,
        env: Option<&BTreeMap<String, String>>,
        signal: Option<AbortSignal>,
    ) -> Result<String> {
        let mut payload = json!({"command": command});
        if let Some(env) = env {
            payload["env"] = json!(env);
        }
        let response = self
            .ssh
            .request("executable", payload, signal, false)
            .await
            .map_err(|error| {
                if error.code.as_deref() == Some("SUBPROCESS_EXECUTABLE_NOT_FOUND") {
                    Error::executable_not_found(error.message)
                } else {
                    error
                }
            })?;
        parse_remote_path(response, "executable lookup")
    }

    pub async fn terminal_environment(
        &self,
        signal: Option<AbortSignal>,
    ) -> Result<SubprocessTerminalEnvironment> {
        let value = self
            .ssh
            .request("terminal.environment", json!({}), signal, false)
            .await?;
        parse_terminal_environment(value)
    }

    /// Start one ordinary remote process. Admission failure is synchronous in
    /// the TypeScript API and therefore returned before handle construction here.
    pub fn spawn(self: &Arc<Self>, spec: SubprocessSpawnSpec) -> Result<RemoteProcess> {
        self.lifetime.throw_if_aborted()?;
        if let Some(signal) = &spec.signal {
            signal.throw_if_aborted()?;
        }
        let process = RemoteProcess::new(self.ssh.clone(), spec);
        let inner = process.inner();
        self.live
            .lock()
            .expect("live process set poisoned")
            .push(Arc::downgrade(&inner));
        let process_weak = Arc::downgrade(&inner);
        let runtime_weak = Arc::downgrade(self);
        let removal_target = inner.clone();
        tokio_spawn(async move {
            let Some(inner) = process_weak.upgrade() else {
                return;
            };
            if process_done(&inner).await.is_err() {
                return;
            }
            if wait_process_exit(inner.clone(), None).await.is_err() {
                return;
            }
            process_streams_closed(&inner).await;
            if let Some(runtime) = runtime_weak.upgrade() {
                runtime.remove_live_process(&removal_target);
            }
        });
        Ok(process)
    }

    pub async fn spawn_terminal(
        self: &Arc<Self>,
        spec: SubprocessTerminalSpawnSpec,
    ) -> Result<TerminalHandle> {
        self.lifetime.throw_if_aborted()?;
        let signal = match spec.signal.clone() {
            Some(caller) => AbortSignal::any([caller, self.lifetime.clone()]),
            None => self.lifetime.clone(),
        };
        signal.throw_if_aborted()?;
        let allocation = self.terminal_allocations.begin();
        let result = terminal::allocate_terminal(self.ssh.clone(), spec, signal, {
            let runtime = Arc::downgrade(self);
            Arc::new(move |id| {
                if let Some(runtime) = runtime.upgrade() {
                    runtime.remove_terminal(id);
                }
            })
        })
        .await;
        if let Err(error) = &result {
            if error.remote_cleanup_unknown {
                self.allocation_cleanup_errors
                    .lock()
                    .expect("allocation cleanup errors poisoned")
                    .push(error.clone());
            }
        } else if let Ok(handle) = &result {
            self.terminals
                .lock()
                .expect("terminal set poisoned")
                .push(Arc::downgrade(&handle.inner()));
        }
        drop(allocation);
        result
    }

    fn remove_live_process(&self, target: &Arc<RemoteProcessInner>) {
        self.live
            .lock()
            .expect("live process set poisoned")
            .retain(|candidate| {
                candidate
                    .upgrade()
                    .is_some_and(|candidate| !Arc::ptr_eq(&candidate, target))
            });
    }

    fn remove_terminal(&self, id: &str) {
        self.terminals
            .lock()
            .expect("terminal set poisoned")
            .retain(|candidate| {
                candidate
                    .upgrade()
                    .is_some_and(|candidate| candidate.id != id)
            });
    }

    /// Dispose the provider. All ordinary process termination, terminal
    /// termination, pending allocation cleanup, and output-stream closure are
    /// joined; every failure is preserved in one aggregate-shaped error.
    pub async fn dispose(&self) -> Result<()> {
        self.lifetime.abort("SSH subprocess provider disposed");
        let processes: Vec<_> = self
            .live
            .lock()
            .expect("live process set poisoned")
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for process in &processes {
            terminate_process(process);
        }
        let allocation_tracker = self.terminal_allocations.clone();
        let allocations = async move {
            allocation_tracker.wait_zero().await;
        };
        let terminals: Vec<_> = self
            .terminals
            .lock()
            .expect("terminal set poisoned")
            .iter()
            .filter_map(Weak::upgrade)
            .collect();

        let mut jobs = Vec::new();
        for process in processes {
            jobs.push(tokio_spawn(async move {
                let result = wait_process_exit(process.clone(), None).await;
                close_process_streams(&process);
                result.map(|_| ())
            }));
        }
        for terminal in terminals {
            jobs.push(tokio_spawn(async move {
                terminal::terminate_terminal(terminal).await
            }));
        }
        allocations.await;
        let mut errors = self
            .allocation_cleanup_errors
            .lock()
            .expect("allocation cleanup errors poisoned")
            .clone();
        for job in jobs {
            match job.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => errors.push(error),
                Err(error) => errors.push(Error::new(format!(
                    "SSH cleanup task failed to join: {error}"
                ))),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Error::aggregate(
                "SSH process cleanup could not be confirmed",
                errors,
            ))
        }
    }
}
