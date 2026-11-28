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
