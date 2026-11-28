#[cfg(test)]
mod behavior_tests;
mod collector;
mod connection;
mod process;
mod runtime;
mod signal;
mod stream;
mod terminal;
mod types;

pub use collector::RemoteCollectedOutput;
pub use connection::{ByteDuplex, SshConnection};
pub use process::{RemoteProcess, SubprocessCollectedOutputs};
pub use runtime::SshSubprocessRuntime;
pub use signal::AbortSignal;
pub use stream::{ChannelReader, ChannelWriter, ControlEndpoint};
pub use terminal::TerminalHandle;
pub use types::*;

// Compatibility adapter for the crate's current low-level execution seam.
use dsh_ssh_ssh_helper_runtime::units::u106c::Transport;
use dsh_subprocess_subprocess::units::u111c::{InteractiveChild, InteractiveProvider};
use dsh_subprocess_subprocess::{ExecutionProvider, RunningProcess, SpawnSpec};
use serde_json::json;
use std::{collections::BTreeMap, io, sync::Arc};

pub struct RemoteProcesses(pub Arc<dyn Transport>);

impl RemoteProcesses {
    pub fn resolve_executable(
        &self,
        command: &str,
        environment: Option<&BTreeMap<String, String>>,
    ) -> io::Result<String> {
        let mut payload = json!({"command":command});
        if let Some(environment) = environment {
            payload["env"] = json!(environment);
        }
        let response = self.0.request("executable", payload).map_err(|error| {
            let kind = if error.code.as_deref() == Some("SUBPROCESS_EXECUTABLE_NOT_FOUND") {
                io::ErrorKind::NotFound
            } else {
                io::ErrorKind::Other
            };
            io::Error::new(kind, error)
        })?;
        response
            .as_str()
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid remote executable path")
            })
    }
}

impl ExecutionProvider for RemoteProcesses {
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
        self.0.spawn(spec)
    }
}

impl InteractiveProvider for RemoteProcesses {
    fn spawn_interactive(&self, spec: SpawnSpec) -> io::Result<InteractiveChild> {
        self.0.spawn_interactive(spec)
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    use dsh_ssh_ssh_helper_runtime::units::u106c::RemoteError;
    use serde_json::Value;

    struct Fixture;
    impl Transport for Fixture {
        fn request(
            &self,
            method: &'static str,
            params: Value,
        ) -> std::result::Result<Value, RemoteError> {
            assert_eq!(method, "executable");
            match params["command"].as_str().unwrap() {
                "found" => Ok(json!("/remote/bin/found")),
                "empty" => Ok(json!("")),
                _ => Err(RemoteError {
                    code: Some("SUBPROCESS_EXECUTABLE_NOT_FOUND".into()),
                    message: "remote executable missing".into(),
                }),
            }
        }
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            unreachable!()
        }
        fn spawn_interactive(&self, _: SpawnSpec) -> io::Result<InteractiveChild> {
            unreachable!()
        }
    }

    #[test]
    fn resolves_executables_remotely_and_routes_missing_and_malformed_responses() {
        let provider = RemoteProcesses(Arc::new(Fixture));
        assert_eq!(
            provider.resolve_executable("found", None).unwrap(),
            "/remote/bin/found"
        );
        assert_eq!(
            provider
                .resolve_executable("empty", None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            provider
                .resolve_executable("missing", None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }
}
