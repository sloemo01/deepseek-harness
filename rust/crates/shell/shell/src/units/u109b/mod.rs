mod types;

pub use types::*;

pub use crate::{
    ExpiryPolicy, SandboxProvider, ShellConfig, ShellExecutor as LegacyShellExecutor, ShellRequest,
    ShellSpec,
};
use dsh_subprocess_subprocess::RunningProcess;
pub use dsh_subprocess_subprocess::units::u111c::DSH_ENV_PREFIX;
use std::{collections::BTreeMap, ffi::OsString, io};

pub type ManagedEnvironment = BTreeMap<OsString, OsString>;

/// Compatibility view over the executor implementation currently provided by
/// the crate-level migration scaffold. The source-fidelity service contract is
/// [`types::ShellExecutor`]; this trait remains so existing migration units do
/// not lose the already implemented local executor behavior.
pub trait ShellService: Send + Sync {
    fn resolve(&self, request: ShellRequest) -> io::Result<ShellSpec>;
    fn execute(&self, spec: ShellSpec) -> io::Result<Box<dyn RunningProcess>>;
}

impl ShellService for LegacyShellExecutor {
    fn resolve(&self, request: ShellRequest) -> io::Result<ShellSpec> {
        self.resolve(request)
    }

    fn execute(&self, spec: ShellSpec) -> io::Result<Box<dyn RunningProcess>> {
        self.execute(spec)
    }
}

impl From<ShellExpiryPolicy> for ExpiryPolicy {
    fn from(policy: ShellExpiryPolicy) -> Self {
        match policy {
            ShellExpiryPolicy::Kill => Self::Kill,
            ShellExpiryPolicy::None => Self::None,
        }
    }
}

impl From<ExpiryPolicy> for ShellExpiryPolicy {
    fn from(policy: ExpiryPolicy) -> Self {
        match policy {
            ExpiryPolicy::Kill => Self::Kill,
            ExpiryPolicy::None => Self::None,
        }
    }
}

pub fn apply_managed_environment(request: &mut ShellRequest, managed: ManagedEnvironment) {
    for (key, value) in managed {
        #[cfg(windows)]
        request.env.retain(|candidate, _| {
            !candidate
                .to_string_lossy()
                .eq_ignore_ascii_case(&key.to_string_lossy())
        });
        request.env.insert(key, Some(value));
    }
}

/// The terminal exit fact recovered from a rendered shell-tool result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExitStatus<'a> {
    Code(f64),
    Signal(&'a str),
}

/// The exit status recovered from a rendered result, with the output body the
/// marker was split off from. The enum payload preserves the TypeScript union
/// exactly: a result has either `exitCode` or `signal`, never both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParsedExitStatus<'a> {
    pub body: &'a str,
    pub status: ExitStatus<'a>,
}

impl<'a> ParsedExitStatus<'a> {
    pub fn exit_code(&self) -> Option<f64> {
        match self.status {
            ExitStatus::Code(code) => Some(code),
            ExitStatus::Signal(_) => None,
        }
    }

    pub fn signal(&self) -> Option<&'a str> {
        match self.status {
            ExitStatus::Code(_) => None,
            ExitStatus::Signal(signal) => Some(signal),
        }
    }
}

fn parse_exit_code(digits: &str) -> f64 {
    // JavaScript's Number constructor rounds decimal digits to the nearest
    // double and produces Infinity on overflow. Rust's decimal parser uses the
    // same double rounding and represents overflow as infinity.
    digits.parse::<f64>().unwrap_or(f64::INFINITY)
}

/// Split a rendered shell-tool result into its output body and structured
/// exit status — the inverse of the final `[exit code: N]` or
/// `[killed by signal: X]` marker line emitted by shell-tool renderers.
///
/// Both markers require a leading newline and the end of the string. Signal
/// markers are checked first, exactly as in the TypeScript implementation;
/// absent both markers the result is a clean exit 0 with the body verbatim.
pub fn parse_exit_status(text: &str) -> ParsedExitStatus<'_> {
    if let Some((body, line)) = text.rsplit_once('\n') {
        if let Some(signal) = line
            .strip_prefix("[killed by signal: ")
            .and_then(|line| line.strip_suffix(']'))
            && !signal.is_empty()
            && !signal.contains(']')
        {
            return ParsedExitStatus {
                body,
                status: ExitStatus::Signal(signal),
            };
        }
        if let Some(digits) = line
            .strip_prefix("[exit code: ")
            .and_then(|line| line.strip_suffix(']'))
            && !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            return ParsedExitStatus {
                body,
                status: ExitStatus::Code(parse_exit_code(digits)),
            };
        }
    }
    ParsedExitStatus {
        body: text,
        status: ExitStatus::Code(0.0),
    }
}

/// Tuple-returning compatibility form retained for callers of the first Rust
/// migration implementation.
pub fn parse_exit_status_parts(text: &str) -> (&str, ExitStatus<'_>) {
    let parsed = parse_exit_status(text);
    (parsed.body, parsed.status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{self, json};
    use dsh_prelude::{anyhow, async_trait};
    use std::sync::{Arc, Mutex};

    #[test]
    fn exit_status_is_only_taken_from_a_final_marker_line() {
        let parsed = parse_exit_status("out\n[exit code: 4]");
        assert_eq!(parsed.body, "out");
        assert_eq!(parsed.exit_code(), Some(4.0));
        assert_eq!(parsed.signal(), None);

        let parsed = parse_exit_status("\n[killed by signal: SIGINT]");
        assert_eq!(parsed.body, "");
        assert_eq!(parsed.signal(), Some("SIGINT"));

        assert_eq!(parse_exit_status("").body, "");
        assert_eq!(parse_exit_status("").exit_code(), Some(0.0));
        for output in [
            "[exit code: 4]",
            "out\n[exit code: -4]",
            "out\n[exit code: 4]\nmore",
            "[killed by signal: SIGINT]",
        ] {
            let parsed = parse_exit_status(output);
            assert_eq!(parsed.body, output);
            assert_eq!(parsed.exit_code(), Some(0.0));
        }
    }

    #[test]
    fn parse_exit_status_matches_the_typescript_render_contract() {
        let clean = parse_exit_status("hi\n\n");
        assert_eq!(clean.body, "hi\n\n");
        assert_eq!(clean.exit_code(), Some(0.0));

        let exit = parse_exit_status("oops\n[exit code: 3]");
        assert_eq!(exit.body, "oops");
        assert_eq!(exit.exit_code(), Some(3.0));

        let signal = parse_exit_status("gone\n[killed by signal: SIGKILL]");
        assert_eq!(signal.body, "gone");
        assert_eq!(signal.signal(), Some("SIGKILL"));

        let timeout = parse_exit_status("slow\n[timed out after 100ms]\n[exit code: 143]");
        assert_eq!(timeout.body, "slow\n[timed out after 100ms]");
        assert_eq!(timeout.exit_code(), Some(143.0));
    }

    #[test]
    fn parse_exit_status_preserves_javascript_number_edges_and_unicode_body() {
        let huge = format!("x\n[exit code: {}]", "9".repeat(1000));
        assert_eq!(parse_exit_status(&huge).exit_code(), Some(f64::INFINITY));

        let parsed = parse_exit_status("héllo \n[exit code: 0007]");
        assert_eq!(parsed.body, "héllo ");
        assert_eq!(parsed.exit_code(), Some(7.0));
    }

    #[test]
    fn managed_overlay_wins_over_ordinary_request_environment() {
        let mut request = ShellRequest::default();
        request.env.insert("DSH_SHELL".into(), Some("0".into()));
        request.env.insert("WORK".into(), Some("value".into()));
        apply_managed_environment(
            &mut request,
            ManagedEnvironment::from([("DSH_SHELL".into(), "1".into())]),
        );
        assert_eq!(request.env[&OsString::from("DSH_SHELL")], Some("1".into()));
        assert_eq!(request.env[&OsString::from("WORK")], Some("value".into()));
    }

    #[test]
    fn scaffold_projections_preserve_tail_facts_without_inventing_spills() {
        let read = || dsh_subprocess_subprocess::OutputRead {
            bytes: b"hi".to_vec(),
            next_offset: 7,
            lossy: true,
        };
        let output = SubprocessOutputRead::from(read());
        assert_eq!(output.text, "hi");
        assert_eq!(output.next_offset, 7);
        assert!(output.lossy);
        assert_eq!(output.spill_path, None);
        let collected = CollectedOutput::from(read());
        assert_eq!(collected.text, "hi");
        assert!(collected.truncated);
        assert_eq!(collected.spill_path, None);

        assert_eq!(
            ExpiryPolicy::from(ShellExpiryPolicy::None),
            ExpiryPolicy::None
        );
        assert_eq!(
            ShellExpiryPolicy::from(ExpiryPolicy::Kill),
            ShellExpiryPolicy::Kill
        );
    }

    #[test]
    fn managed_environment_keys_are_namespace_checked() {
        assert_eq!(
            DshEnvironmentKey::new("DSH_SESSION_ID").unwrap().as_str(),
            "DSH_SESSION_ID"
        );
        assert!(DshEnvironmentKey::new("SESSION_ID").is_err());
        let error = serde_json::from_str::<DshEnvironmentKey>(json!("PATH").to_string().as_str())
            .unwrap_err();
        assert!(error.to_string().contains("DSH_"));
    }

    #[test]
    fn managed_entries_merge_after_ordinary_entries() {
        let ordinary = BTreeMap::from([
            ("DSH_SHELL".to_owned(), "0".to_owned()),
            ("WORK".to_owned(), "value".to_owned()),
        ]);
        let managed =
            DshEnvironment::from([(DshEnvironmentKey::new("DSH_SHELL").unwrap(), "1".to_owned())]);
        assert_eq!(
            merge_shell_environment(Some(&ordinary), Some(&managed)),
            BTreeMap::from([
                ("DSH_SHELL".to_owned(), "1".to_owned()),
                ("WORK".to_owned(), "value".to_owned())
            ])
        );
    }

    #[test]
    fn wire_shapes_use_the_typescript_camel_case_contract() {
        assert_eq!(
            serde_json::to_value(ShellExecRequest::new("echo hi")).unwrap(),
            json!({"command":"echo hi"})
        );

        let result = ShellRunResult {
            exit_code: None,
            signal: Some("SIGTERM".into()),
            timed_out: true,
            aborted: false,
            timeout_ms: 1000.0,
            stdout: CollectedOutput {
                text: "out".into(),
                truncated: true,
                spill_path: Some("/tmp/stdout".into()),
            },
            stderr: CollectedOutput::default(),
            sandbox: Some(ShellSandboxInfo {
                mode: SandboxMode::WorkspaceWrite,
                denied: true,
                enforcement: Some(SandboxEnforcement::Partial),
                runner_failed: None,
            }),
        };
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({
                "exitCode": null,
                "signal": "SIGTERM",
                "timedOut": true,
                "aborted": false,
                "timeoutMs": 1000.0,
                "stdout": {"text":"out","truncated":true,"spillPath":"/tmp/stdout"},
                "stderr": {"text":"","truncated":false},
                "sandbox": {"mode":"workspace-write","denied":true,"enforcement":"partial"}
            })
        );
    }

    struct StubExecution {
        status: Mutex<ShellProcessStatus>,
        timeout_ms: f64,
    }

    #[async_trait]
    impl ShellProcess for StubExecution {
        fn status(&self) -> ShellProcessStatus {
            *self.status.lock().expect("stub status")
        }

        fn exit_code(&self) -> Option<i32> {
            None
        }

        fn signal(&self) -> Option<String> {
            None
        }

        async fn done(&self) {}

        fn sandbox(&self) -> Option<ShellSandboxInfo> {
            None
        }

        fn read_output(&self) -> ShellProcessRead {
            ShellProcessRead::default()
        }

        fn observed(&self) -> ShellObservedStreams {
            ShellObservedStreams::default()
        }

        fn kill(&self) -> bool {
            let mut status = self.status.lock().expect("stub status");
            if *status != ShellProcessStatus::Running {
                return false;
            }
            *status = ShellProcessStatus::Killed;
            true
        }
    }

    #[async_trait]
    impl ShellExecution for StubExecution {
        async fn result(&self) -> anyhow::Result<ShellRunResult> {
            Ok(ShellRunResult {
                exit_code: Some(0),
                signal: None,
                timed_out: false,
                aborted: false,
                timeout_ms: self.timeout_ms,
                stdout: CollectedOutput {
                    text: "ok".into(),
                    truncated: false,
                    spill_path: None,
                },
                stderr: CollectedOutput::default(),
                sandbox: None,
            })
        }
    }

    struct StubExecutor;

    #[async_trait]
    impl ShellExecutor for StubExecutor {
        fn resolve(&self, request: ShellExecRequest) -> anyhow::Result<ShellExecSpec> {
            Ok(ShellExecSpec {
                command: request.command,
                workdir: request.workdir.unwrap_or_else(|| "/stub".into()),
                timeout_ms: request.timeout_ms.unwrap_or(1000.0),
                on_expiry: request.on_expiry.unwrap_or_default(),
                stdout_max_bytes: request.stdout_max_bytes.unwrap_or(64_000.0),
                signal: request.signal,
                stdin: request.stdin,
                env: request.env,
                dsh_env: request.dsh_env,
                sandbox_policy: request.sandbox_policy,
            })
        }

        async fn execute(&self, spec: ShellExecSpec) -> anyhow::Result<Arc<dyn ShellExecution>> {
            Ok(Arc::new(StubExecution {
                status: Mutex::new(ShellProcessStatus::Running),
                timeout_ms: spec.timeout_ms,
            }))
        }
    }

    #[test]
    fn concrete_executors_serve_the_source_service_contract() {
        dsh_prelude::futures::executor::block_on(async {
            let executor = StubExecutor;
            assert_eq!(executor.sandbox_mode(), None);
            let spec = executor.resolve(ShellExecRequest::new("echo hi")).unwrap();
            assert_eq!(spec.workdir, "/stub");
            assert_eq!(spec.timeout_ms, 1000.0);
            assert_eq!(spec.on_expiry, ShellExpiryPolicy::Kill);
            assert_eq!(spec.stdout_max_bytes, 64_000.0);

            let execution = executor.execute(spec).await.unwrap();
            assert_eq!(execution.status(), ShellProcessStatus::Running);
            assert_eq!(execution.read_output(), ShellProcessRead::default());
            assert_eq!(execution.result().await.unwrap().stdout.text, "ok");
            assert!(execution.kill());
            assert!(!execution.kill());
            assert_eq!(execution.status(), ShellProcessStatus::Killed);
            execution.done().await;
        })
    }
}
