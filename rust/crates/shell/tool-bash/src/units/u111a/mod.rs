use async_trait::async_trait;
use dsh_fs_fs::units::u113a::tool_facade::{Tool, ToolContext, ToolError, ToolSchema};
use dsh_shell_shell::{ShellExecutor, ShellRequest};
use dsh_subprocess_subprocess::{CancellationToken, OutputRead, StopReason};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

const DESCRIPTION: &str = concat!(
    "Execute a bash command (`bash -c`) and return its stdout/stderr. ",
    "Each call runs in a fresh shell; pass `workdir` instead of using `cd`. ",
    "Managed `$DSH_*` variables expose current harness environment facts. ",
    "Long output is truncated to its tail; the full output is saved to a file whose path is reported when available. ",
    "Provide `description` before `command` in the arguments. ",
    "Before any delete or move, verify that the resolved absolute target path is the intended one; never run it against a computed path you have not checked. ",
    "An unset variable expands to an empty string, so guard variables in such paths with `${VAR:?}`. ",
    "Commands may run under a file sandbox; a blocked file operation is reported as `[sandbox: file access denied under <mode> mode]`, a policy denial: do not retry another way.",
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Args {
    #[serde(rename = "description")]
    _description: String,
    command: String,
    timeout_ms: Option<f64>,
    workdir: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Stream {
    pub text: String,
    pub truncated: bool,
}

impl From<OutputRead> for Stream {
    fn from(read: OutputRead) -> Self {
        Self {
            text: read.text().into_owned(),
            truncated: read.lossy,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Foreground {
    kind: &'static str,
    pub cwd: PathBuf,
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub timed_out: bool,
    pub aborted: bool,
    pub timeout_ms: u64,
    pub stdout: Stream,
    pub stderr: Stream,
}

impl Foreground {
    pub fn render(&self) -> String {
        fn stream_text(stream: &Stream) -> String {
            if stream.truncated {
                format!(
                    "{}\n[output truncated; full output: (unavailable)]",
                    stream.text
                )
            } else {
                stream.text.clone()
            }
        }

        let mut body = stream_text(&self.stdout);
        let stderr = stream_text(&self.stderr);
        if !stderr.is_empty() {
            if !body.is_empty() && !body.ends_with('\n') {
                body.push('\n');
            }
            body.push_str("[stderr]\n");
            body.push_str(&stderr);
        }
        if body.is_empty() {
            body.push_str("(no output)");
        }
        let mut append_marker = |text: String| {
            if !body.ends_with('\n') {
                body.push('\n');
            }
            body.push_str(&text);
        };
        if self.timed_out {
            append_marker(format!("[timed out after {}ms]", self.timeout_ms));
        }
        if let Some(signal) = &self.signal {
            append_marker(format!("[killed by signal: {signal}]"));
        } else if let Some(code) = self.exit_code.filter(|&code| code != 0) {
            append_marker(format!("[exit code: {code}]"));
        }
        body
    }
}

pub struct BashTool {
    shell: ShellExecutor,
    environment: Vec<(OsString, OsString)>,
}

impl BashTool {
    pub fn new(shell: ShellExecutor, environment: Vec<(OsString, OsString)>) -> Self {
        Self { shell, environment }
    }

    pub async fn run(&self, input: Value, context: &ToolContext) -> Result<Foreground, ToolError> {
        let args: Args = serde_json::from_value(input)
            .map_err(|error| ToolError::invalid_args(error.to_string()))?;
        let timeout = args
            .timeout_ms
            .map(|milliseconds| {
                Duration::try_from_secs_f64(milliseconds / 1000.0)
                    .ok()
                    .filter(|timeout| !timeout.is_zero())
                    .ok_or_else(|| {
                        ToolError::invalid_args("timeoutMs must be a positive finite number")
                    })
            })
            .transpose()?;
        context.check_cancelled()?;
        let cwd = args
            .workdir
            .as_ref()
            .map_or_else(|| context.cwd.clone(), |path| context.cwd.join(path));
        let cancellation = CancellationToken::default();
        let spec = self
            .shell
            .resolve(ShellRequest {
                command: args.command,
                cwd: Some(cwd.clone()),
                timeout,
                cancellation: cancellation.clone(),
                env: self
                    .environment
                    .iter()
                    .map(|(key, value)| (key.clone(), Some(value.clone())))
                    .collect(),
                ..Default::default()
            })
            .map_err(|error| ToolError::invalid_args(error.to_string()))?;
        let timeout_ms = u64::try_from(spec.timeout().as_millis()).unwrap_or(u64::MAX);
        let process = self.shell.execute(spec).map_err(spawn_failure)?;
        let mut wait = process.wait();
        let outcome = tokio::select! {
            biased;
            outcome = &mut wait => outcome,
            () = context.cancelled() => { cancellation.cancel(); wait.await }
        }
        .map_err(spawn_failure)?;
        if outcome.stopped == Some(StopReason::Cancelled) {
            context.check_cancelled()?;
        }
        Ok(Foreground {
            kind: "foreground",
            cwd,
            exit_code: outcome.exit_code,
            signal: outcome.signal.map(signal_name),
            timed_out: outcome.stopped == Some(StopReason::TimedOut),
            aborted: false,
            timeout_ms,
            stdout: outcome.stdout.into(),
            stderr: outcome.stderr.into(),
        })
    }
}

fn spawn_failure(error: io::Error) -> ToolError {
    let (code, detail) = if error.kind() == io::ErrorKind::NotFound {
        (
            "SUBPROCESS_SPAWN_NOT_FOUND",
            format!("the program or the working directory does not exist ({error})"),
        )
    } else {
        ("SUBPROCESS_SPAWN_FAILED", error.to_string())
    };
    ToolError::new(
        "SubprocessError",
        code,
        format!("cannot start \"bash\": {detail}"),
    )
}

fn signal_name(signal: i32) -> String {
    #[cfg(unix)]
    {
        let name = match signal {
            libc::SIGHUP => "SIGHUP",
            libc::SIGINT => "SIGINT",
            libc::SIGQUIT => "SIGQUIT",
            libc::SIGABRT => "SIGABRT",
            libc::SIGKILL => "SIGKILL",
            libc::SIGTERM => "SIGTERM",
            libc::SIGPIPE => "SIGPIPE",
            libc::SIGSEGV => "SIGSEGV",
            libc::SIGBUS => "SIGBUS",
            libc::SIGILL => "SIGILL",
            libc::SIGFPE => "SIGFPE",
            libc::SIGALRM => "SIGALRM",
            libc::SIGUSR1 => "SIGUSR1",
            libc::SIGUSR2 => "SIGUSR2",
            libc::SIGTRAP => "SIGTRAP",
            _ => return format!("SIG{signal}"),
        };
        return String::from(name);
    }
    #[cfg(not(unix))]
    format!("SIG{signal}")
}

#[async_trait]
impl Tool for BashTool {
    fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: "bash".into(),
            description: DESCRIPTION.into(),
            input_schema: json!({
                "type":"object", "required":["description","command"], "properties": {
                    "description": {"type":"string", "description": "Clear, concise description of what this command does in active voice, 5-10 words (shown in the UI). Examples: \"ls\" → \"List files in current directory\"; \"git status\" → \"Show working tree status\"; \"npm install\" → \"Install package dependencies\"."},
                    "command": {"type":"string", "description":"The bash command to execute."},
                    "timeoutMs": {"type":"number", "description":"Timeout in milliseconds. The executor applies its configured default and cap, and kills the command on expiry."},
                    "workdir": {"type":"string", "description":"Working directory for this command. Defaults to the session workspace; a relative path is resolved against it."}
                }
            }),
        }
    }

    fn output_schema(&self) -> Value {
        let stream = json!({"type":"object", "additionalProperties":false, "required":["text","truncated"],
            "properties":{"text":{"type":"string"},"truncated":{"type":"boolean"}}});
        json!({"type":"object", "additionalProperties":false,
            "required":["kind","cwd","exitCode","signal","timedOut","aborted","timeoutMs","stdout","stderr"],
            "properties":{"kind":{"const":"foreground"},"cwd":{"type":"string"},
                "exitCode":{"oneOf":[{"type":"integer"},{"type":"null"}]},
                "signal":{"oneOf":[{"type":"string"},{"type":"null"}]},
                "timedOut":{"type":"boolean"},"aborted":{"type":"boolean"},"timeoutMs":{"type":"number"},
                "stdout":stream, "stderr":stream}})
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        serde_json::to_value(self.run(input, context).await?)
            .map_err(|error| ToolError::new("ToolError", "TOOL_RESULT_INVALID", error.to_string()))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use dsh_shell_bash_local::units::u110b::{default_config, local_bash};

    #[tokio::test]
    async fn renders_nonzero_and_empty_results_and_refuses_pre_cancelled_calls() {
        let cwd = std::env::current_dir().unwrap();
        let mut config = default_config(cwd.clone());
        config.program = "/bin/bash".into();
        let tool = BashTool::new(local_bash(config), Vec::new());
        let context = ToolContext {
            cwd,
            cancellation: Default::default(),
        };
        let run = |command: &str| {
            tool.run(
                json!({"description":"Run command","command":command}),
                &context,
            )
        };
        let result = run("printf 'out'; printf 'err' >&2; exit 7").await.unwrap();
        assert_eq!(result.render(), "out\n[stderr]\nerr\n[exit code: 7]");
        assert_eq!(run(":").await.unwrap().render(), "(no output)");
        let error = tool.execute(json!({}), &context).await.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGS");
        context.cancellation.cancel();
        assert_eq!(run(":").await.unwrap_err().code, "ABORTED");
    }
}

pub mod native {
    //! Migration unit `u111a`: native bash shell tool behavior.
    //!
    //! This module owns argument validation, foreground process execution, output
    //! retention, model-facing rendering, and the pure presentation parsing rules.
    //! Commands are argv-launched (`%SHELL%` plus fixed wrapper arguments), never
    //! concatenated into another shell string by Rust.

    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
    pub const MAX_TIMEOUT_MS: u64 = 600_000;
    pub const OUTPUT_TAIL_BYTES: usize = 32 * 1024;
    pub const SHELL_PROGRAM: &str = "bash";
    pub const DSH_ENV_PREFIX: &str = "DSH_";

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ToolArgsError(pub Vec<String>);
    impl std::fmt::Display for ToolArgsError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0.join("\n"))
        }
    }
    impl std::error::Error for ToolArgsError {}
    fn invalid(message: impl Into<String>) -> ToolArgsError {
        ToolArgsError(vec![message.into()])
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ShellToolArgs {
        pub command: String,
        pub description: String,
        pub timeout_ms: Option<u64>,
        pub workdir: Option<PathBuf>,
        pub run_in_background: bool,
        pub sandbox_permissions: Option<String>,
        pub justification: Option<String>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct AdvertisedArgs {
        pub escalation: bool,
        pub background: bool,
    }

    pub fn validate_escalation_args(
        permissions: Option<&str>,
        justification: Option<&str>,
    ) -> Result<(), ToolArgsError> {
        let mut errors = Vec::new();
        let known = matches!(
            permissions,
            None | Some("read-only") | Some("workspace-write") | Some("danger-full-access")
        );
        if !known {
            errors.push(format!("invalid sandbox_permissions: expected read-only, workspace-write, or danger-full-access, got {:?}", permissions.unwrap_or("")));
        }
        if permissions.is_some() && justification.is_none_or(|text| text.trim().is_empty()) {
            errors.push(
                "justification is required when sandbox_permissions requests a wider mode".into(),
            );
        }
        if permissions.is_none() && justification.is_some_and(|text| !text.trim().is_empty()) {
            errors.push("justification requires sandbox_permissions".into());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ToolArgsError(errors))
        }
    }

    pub fn validate_args(
        args: &ShellToolArgs,
        effective_mode: Option<&str>,
        advertised: AdvertisedArgs,
    ) -> Result<(), ToolArgsError> {
        if args.command.trim().is_empty() {
            return Err(invalid("invalid command: expected a non-empty string"));
        }
        if args.description.trim().is_empty() {
            return Err(invalid("invalid description: expected a non-empty string"));
        }
        if let Some(timeout) = args.timeout_ms {
            if timeout == 0 {
                return Err(invalid(format!(
                    "invalid timeoutMs: expected a positive number, got {timeout}"
                )));
            }
        }
        if !advertised.escalation
            && (args.sandbox_permissions.is_some()
                || args
                    .justification
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty()))
        {
            return Err(invalid(
                "sandbox_permissions and justification are not available in this composition (no sandboxing executor to escalate)",
            ));
        }
        if !advertised.background && args.run_in_background {
            return Err(invalid(
                "run_in_background is disabled for this deployment (enableRunInBackground: false)",
            ));
        }
        if args.sandbox_permissions.as_deref() == effective_mode {
            return Ok(());
        }
        let justification = if args.sandbox_permissions.is_none()
            && args
                .justification
                .as_deref()
                .is_some_and(|text| text.trim().is_empty())
        {
            None
        } else {
            args.justification.as_deref()
        };
        validate_escalation_args(args.sandbox_permissions.as_deref(), justification)
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CollectedOutput {
        pub text: String,
        pub truncated: bool,
        pub spill_path: Option<PathBuf>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ShellSandboxInfo {
        pub mode: String,
        pub denied: bool,
        pub runner_failed: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ShellRunResult {
        pub stdout: CollectedOutput,
        pub stderr: CollectedOutput,
        pub exit_code: i32,
        pub signal: Option<String>,
        pub timed_out: bool,
        pub timeout_ms: u64,
        pub stopped: Option<String>,
        pub sandbox: Option<ShellSandboxInfo>,
    }

    fn stream_text(output: &CollectedOutput) -> String {
        if !output.truncated {
            return output.text.clone();
        }
        format!(
            "{}\n[output truncated; full output: {}]",
            output.text,
            output
                .spill_path
                .as_ref()
                .map_or("(unavailable)".into(), |path| path.display().to_string())
        )
    }

    pub fn sandbox_denial_marker(mode: &str) -> String {
        format!("[sandbox: file access denied under {mode} mode]")
    }

    pub fn escalation_hint_marker(subject: &str) -> String {
        format!(
            "[sandbox escalation available: retry this exact {subject} once with sandbox_permissions set to a wider mode and a justification if the user approves]"
        )
    }

    /// Shape one finished run into the exact text the model sees. Non-zero exits
    /// are command results, not infrastructure errors; the final exit marker is
    /// kept last because presentation parses it from the final line.
    pub fn render_result(result: &ShellRunResult, escalation_modes: &[&str]) -> String {
        let out = stream_text(&result.stdout);
        let err = stream_text(&result.stderr);
        let mut body = out;
        if !err.is_empty() {
            if !body.is_empty() && !body.ends_with('\n') {
                body.push('\n');
            }
            body.push_str("[stderr]\n");
            body.push_str(&err);
        }
        if body.is_empty() {
            body = "(no output)".into();
        }
        let mut markers = Vec::new();
        if let Some(sandbox) = &result.sandbox {
            if sandbox.denied {
                markers.push(sandbox_denial_marker(&sandbox.mode));
                if !escalation_modes.is_empty() {
                    markers.push(escalation_hint_marker("command"));
                }
            }
        }
        if result.timed_out {
            markers.push(format!("[timed out after {}ms]", result.timeout_ms));
        }
        if let Some(stopped) = &result.stopped {
            markers.push(format!("[stopped: {stopped}]"));
        }
        if let Some(signal) = &result.signal {
            markers.push(format!("[killed by signal: {signal}]"));
        } else if result.exit_code != 0 {
            markers.push(format!("[exit code: {}]", result.exit_code));
        }
        if markers.is_empty() {
            return body;
        }
        if !body.ends_with('\n') {
            body.push('\n');
        }
        body + &markers.join("\n")
    }

    pub fn render_promoted(job_id: &str, timeout_ms: u64, output: &str) -> String {
        let mut body = if output.is_empty() {
            String::new()
        } else if output.ends_with('\n') {
            output.to_owned()
        } else {
            format!("{output}\n")
        };
        body.push_str(&format!(
            "[still running after {timeout_ms}ms; moved to background job {job_id}]"
        ));
        body
    }

    pub fn render_job_read(
        delta: &str,
        lossy: bool,
        spill_paths: &[PathBuf],
        sandbox: Option<&ShellSandboxInfo>,
        escalation_modes: &[&str],
    ) -> String {
        let mut notices = Vec::new();
        if lossy {
            let paths = if spill_paths.is_empty() {
                "(unavailable)".into()
            } else {
                spill_paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            notices.push(format!(
                "[some output was dropped from memory; full output: {paths}]"
            ));
        }
        if let Some(sandbox) = sandbox {
            if sandbox.runner_failed {
                notices.push(format!("[sandbox: the sandbox runner itself failed under {} mode — the command did not run; this is a sandbox problem, not a command failure]", sandbox.mode));
            } else if sandbox.denied {
                notices.push(sandbox_denial_marker(&sandbox.mode));
                if !escalation_modes.is_empty() {
                    notices.push(escalation_hint_marker("command"));
                }
            }
        }
        if notices.is_empty() {
            return delta.into();
        }
        format!(
            "{}{}{}",
            delta,
            if !delta.is_empty() && !delta.ends_with('\n') {
                "\n"
            } else {
                ""
            },
            notices.join("\n")
        )
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ParsedExitStatus {
        Exit { body: String, exit_code: i32 },
        Signal { body: String, signal: String },
    }

    /// Inverse of the render marker contract. A marker counts only when it is the
    /// final line and preceded by a newline, exactly as in the TypeScript Host.
    pub fn parse_exit_status(text: &str) -> ParsedExitStatus {
        if let Some(line) = text.rsplit('\n').next() {
            if let Some(signal) = line
                .strip_prefix("[killed by signal: ")
                .and_then(|line| line.strip_suffix(']'))
            {
                if !signal.is_empty() && !signal.contains(['\n', ']']) {
                    let index = text.len() - line.len() - 1;
                    if text.as_bytes().get(index) == Some(&b'\n') {
                        return ParsedExitStatus::Signal {
                            body: text[..index].into(),
                            signal: signal.into(),
                        };
                    }
                }
            }
            if let Some(code) = line
                .strip_prefix("[exit code: ")
                .and_then(|line| line.strip_suffix(']'))
                .and_then(|line| line.parse::<i32>().ok())
            {
                let index = text.len() - line.len() - 1;
                if text.as_bytes().get(index) == Some(&b'\n') {
                    return ParsedExitStatus::Exit {
                        body: text[..index].into(),
                        exit_code: code,
                    };
                }
            }
        }
        ParsedExitStatus::Exit {
            body: text.into(),
            exit_code: 0,
        }
    }

    fn tail_bytes(bytes: &[u8], cap: usize) -> (String, bool) {
        if bytes.len() <= cap {
            return (String::from_utf8_lossy(bytes).into_owned(), false);
        }
        let mut start = bytes.len() - cap;
        while start < bytes.len() && !std::str::from_utf8(&bytes[start..]).is_ok() {
            start += 1;
        }
        (String::from_utf8_lossy(&bytes[start..]).into_owned(), true)
    }

    fn status_signal(status: ExitStatus) -> Option<String> {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            status.signal().map(|signal| format!("{signal}"))
        }
        #[cfg(not(unix))]
        {
            let _ = status;
            None
        }
    }

    /// Run one foreground command. stdout/stderr are drained concurrently so a
    /// noisy process cannot deadlock on full pipes. The retained stream is the
    /// final bytes, matching the model contract's tail-truncation behavior.
    pub fn run_foreground(
        command: &str,
        workdir: Option<&Path>,
        timeout_ms: u64,
    ) -> std::io::Result<ShellRunResult> {
        let mut process = Command::new(SHELL_PROGRAM);
        process.args(["-c", command]);
        if let Some(workdir) = workdir {
            process.current_dir(workdir);
        }
        let mut child = process
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let out_reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes);
            bytes
        });
        let err_reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            bytes
        });
        let start = Instant::now();
        let timeout = Duration::from_millis(timeout_ms);
        let mut timed_out = false;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() >= timeout {
                timed_out = true;
                let _ = child.kill();
                break child.wait()?;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let stdout_bytes = out_reader.join().unwrap_or_default();
        let stderr_bytes = err_reader.join().unwrap_or_default();
        let (stdout_text, stdout_truncated) = tail_bytes(&stdout_bytes, OUTPUT_TAIL_BYTES);
        let (stderr_text, stderr_truncated) = tail_bytes(&stderr_bytes, OUTPUT_TAIL_BYTES);
        Ok(ShellRunResult {
            stdout: CollectedOutput {
                text: stdout_text,
                truncated: stdout_truncated,
                spill_path: None,
            },
            stderr: CollectedOutput {
                text: stderr_text,
                truncated: stderr_truncated,
                spill_path: None,
            },
            exit_code: status.code().unwrap_or(if status_signal(status).is_some() {
                -1
            } else {
                1
            }),
            signal: status_signal(status),
            timed_out,
            timeout_ms,
            stopped: None,
            sandbox: None,
        })
    }

    pub fn execute_and_render(
        args: &ShellToolArgs,
        effective_mode: Option<&str>,
        advertised: AdvertisedArgs,
    ) -> Result<String, ToolArgsError> {
        validate_args(args, effective_mode, advertised)?;
        let timeout = args
            .timeout_ms
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .min(MAX_TIMEOUT_MS);
        match run_foreground(&args.command, args.workdir.as_deref(), timeout) {
            Ok(result) => Ok(render_result(&result, &[])),
            Err(error) => Ok(format!(
                "(no output)\n[exit code: 1]\n[stderr]\nfailed to start {SHELL_PROGRAM}: {error}"
            )),
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum CallView {
        Terminal {
            title: String,
            description: String,
            cwd: Option<PathBuf>,
        },
        Generic {
            title: String,
            raw_input: String,
            content: String,
        },
    }

    pub fn present_call(args: &ShellToolArgs) -> CallView {
        if args.run_in_background {
            CallView::Generic {
                title: args.command.clone(),
                raw_input: args.command.clone(),
                content: args.description.clone(),
            }
        } else {
            CallView::Terminal {
                title: args.command.clone(),
                description: args.description.clone(),
                cwd: args.workdir.clone(),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn renders_stdout_stderr_and_exit_marker_in_order() {
            let result = ShellRunResult {
                stdout: CollectedOutput {
                    text: "out\n".into(),
                    truncated: false,
                    spill_path: None,
                },
                stderr: CollectedOutput {
                    text: "err\n".into(),
                    truncated: false,
                    spill_path: None,
                },
                exit_code: 7,
                signal: None,
                timed_out: false,
                timeout_ms: 1,
                stopped: None,
                sandbox: None,
            };
            assert_eq!(
                render_result(&result, &[]),
                "out\n[stderr]\nerr\n[exit code: 7]"
            );
        }

        #[test]
        fn parses_only_final_exit_marker() {
            assert_eq!(
                parse_exit_status("body\n[exit code: 3]"),
                ParsedExitStatus::Exit {
                    body: "body".into(),
                    exit_code: 3
                }
            );
            assert_eq!(
                parse_exit_status("body[exit code: 3]"),
                ParsedExitStatus::Exit {
                    body: "body[exit code: 3]".into(),
                    exit_code: 0
                }
            );
        }

        #[test]
        fn validates_nonempty_command_and_description() {
            let args = ShellToolArgs {
                command: " ".into(),
                description: "x".into(),
                timeout_ms: None,
                workdir: None,
                run_in_background: false,
                sandbox_permissions: None,
                justification: None,
            };
            assert!(
                validate_args(
                    &args,
                    None,
                    AdvertisedArgs {
                        escalation: false,
                        background: true
                    }
                )
                .is_err()
            );
        }
    }
}

pub use native::*;
