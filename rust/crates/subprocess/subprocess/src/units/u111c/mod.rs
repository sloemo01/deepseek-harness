//! Complete subprocess service-definition surface.
//!
//! This unit ports `packages/subprocess/subprocess/src/{control,error,index,
//! types}.ts` while preserving the earlier Rust interactive/execution facades
//! consumed by neighboring migration lanes.

mod interactive;

pub use interactive::{
    InteractiveChild, InteractiveProvider, InteractiveRead, InteractiveWrite, ManagedProcess,
};

pub mod control;
pub mod environment;
pub mod error;
pub mod runtime;
pub mod types;

pub use control::{
    ControlDuplex, DuplexStream, SUBPROCESS_CONTROL_ENV, SUBPROCESS_CONTROL_FD,
    open_inherited_control_channel,
};
pub use environment::{
    ProxyChildEnvironmentFacts, SENSITIVE_ENV_PATTERN, merge_child_env, proxy_environment_overlay,
    publish_proxy_child_environment_facts, scrubbed_parent_env, sensitive_env_name,
};
pub use error::{
    SUBPROCESS_ERROR_CODES, SubprocessError, SubprocessErrorCode,
    SubprocessExecutableNotFoundError, subprocess_spawn_failure,
};
pub use runtime::{
    SUBPROCESS_SERVICE_KEY, SubprocessRuntime, SubprocessRuntimePlugin, SubprocessRuntimeService,
};
pub use types::{
    CollectedOutput, DshEnvironment, DshEnvironmentKey, InvalidDshEnvironmentKey,
    SubprocessCollect, SubprocessCollectedOutputs, SubprocessControlMode, SubprocessHandle,
    SubprocessOutcome, SubprocessOutputMode, SubprocessOutputRead, SubprocessOutputReader,
    SubprocessReadable, SubprocessResult, SubprocessSpawnSpec, SubprocessSpill,
    SubprocessStdinMode, SubprocessStdio, SubprocessTerminalActivity,
    SubprocessTerminalActivityState, SubprocessTerminalEnvironment, SubprocessTerminalForeground,
    SubprocessTerminalHandle, SubprocessTerminalPlatform, SubprocessTerminalSignal,
    SubprocessTerminalSpawnSpec, SubprocessWritable, is_dsh_environment_key,
};

pub use crate::{
    CancellationToken, ExecutionProvider, OutputChunk, OutputRead, OutputStream, OutputTail,
    ProcessOutcome, ProcessWait, RunningProcess, SpawnSpec, StopReason,
};

pub const DSH_ENV_PREFIX: &str = "DSH_";

#[cfg(test)]
mod service_tests {
    use super::*;
    use dsh_prelude::async_trait;

    struct Reader;

    impl SubprocessOutputReader for Reader {
        fn read_from(&self, _from_byte: f64) -> SubprocessOutputRead {
            SubprocessOutputRead {
                text: String::new(),
                next_offset: 0.0,
                lossy: false,
                spill_path: None,
            }
        }
    }

    struct Handle;

    #[async_trait]
    impl SubprocessHandle for Handle {
        fn take_stdin(&self) -> Option<SubprocessWritable> {
            None
        }

        fn take_stdout(&self) -> Option<SubprocessReadable> {
            None
        }

        fn take_stderr(&self) -> Option<SubprocessReadable> {
            None
        }

        fn take_control(&self) -> Option<ControlDuplex> {
            None
        }

        fn collected(&self) -> SubprocessCollectedOutputs {
            SubprocessCollectedOutputs {
                stdout: Some(std::sync::Arc::new(Reader)),
                stderr: None,
            }
        }

        async fn done(&self) -> SubprocessResult<SubprocessOutcome> {
            Ok(SubprocessOutcome {
                exit_code: Some(0.0),
                signal: None,
            })
        }

        fn terminate(&self) {}

        async fn wait_for_exit(
            &self,
            _signal: Option<tokio_util::sync::CancellationToken>,
        ) -> SubprocessResult<bool> {
            Ok(true)
        }
    }

    struct RuntimeImpl;

    #[async_trait]
    impl SubprocessRuntime for RuntimeImpl {
        async fn resolve_executable(
            &self,
            command: &str,
            _env: Option<&std::collections::BTreeMap<String, String>>,
            _signal: Option<&tokio_util::sync::CancellationToken>,
        ) -> SubprocessResult<String> {
            Ok(format!("/bin/{command}"))
        }

        async fn terminal_environment(
            &self,
            _signal: Option<&tokio_util::sync::CancellationToken>,
        ) -> SubprocessResult<SubprocessTerminalEnvironment> {
            Ok(SubprocessTerminalEnvironment {
                platform: SubprocessTerminalPlatform::Posix,
                default_shell: None,
            })
        }

        fn spawn(
            &self,
            _spec: SubprocessSpawnSpec,
        ) -> SubprocessResult<std::sync::Arc<dyn SubprocessHandle>> {
            Ok(std::sync::Arc::new(Handle))
        }

        async fn spawn_terminal(
            &self,
            _spec: SubprocessTerminalSpawnSpec,
        ) -> SubprocessResult<std::sync::Arc<dyn SubprocessTerminalHandle>> {
            Err(dsh_prelude::anyhow::anyhow!("terminal unsupported in test"))
        }
    }

    fn spec() -> SubprocessSpawnSpec {
        SubprocessSpawnSpec {
            argv: vec!["true".to_string()],
            cwd: "/stub".to_string(),
            stdio: SubprocessStdio {
                stdin: SubprocessStdinMode::Ignore,
                stdout: SubprocessOutputMode::Collect(SubprocessCollect {
                    max_bytes: 1.0,
                    spill: None,
                }),
                stderr: SubprocessOutputMode::Inherit,
                control: None,
            },
            grace_ms: 1.0,
            signal: None,
            env: None,
        }
    }

    #[tokio::test]
    async fn concrete_runtime_registers_once_and_serves_the_abstract_api() {
        let mut runtime = dsh_cordis::Runtime::new();
        runtime
            .mount(&SubprocessRuntimePlugin::new(std::sync::Arc::new(
                RuntimeImpl,
            )))
            .await
            .unwrap();
        let service = runtime
            .get::<SubprocessRuntimeService>(SUBPROCESS_SERVICE_KEY)
            .unwrap();
        let handle = service.spawn(spec()).unwrap();
        let reader = handle.collected().stdout.unwrap();
        assert_eq!(reader.read_from(0.0).next_offset, 0.0);
        handle.terminate();
        assert!(handle.wait_for_exit(None).await.unwrap());
        assert_eq!(handle.done().await.unwrap().exit_code, Some(0.0));

        let duplicate = runtime
            .mount(&SubprocessRuntimePlugin::new(std::sync::Arc::new(
                RuntimeImpl,
            )))
            .await;
        assert!(duplicate.is_err());
    }
}
