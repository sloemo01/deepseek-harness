mod output;
#[cfg(test)]
mod tests;

use dsh_fs_fs::units::u113a::tool_facade::{
    Tool, ToolContext, ToolError, ToolSchema, canonical_tool_schema,
};
use dsh_prelude::async_trait;
use dsh_terminal_terminal::units::u114b::{
    OwnerId, ReadRequest, SendRequest, SessionId, SpawnRequest, Status, TerminalError,
    TerminalService, WaitReason,
};
pub use output::Dialect;
#[cfg(test)]
use output::RESET;
use output::{Markers, Output, trim_output};
use serde_json::{Value, json};
use std::{num::NonZeroUsize, time::Duration};
use tokio::sync::Mutex;
use tokio::time::Instant;

pub struct BashOptions {
    pub backend: String,
    pub timeout: Duration,
    pub max_output_chars: NonZeroUsize,
    pub description: String,
}

impl Default for BashOptions {
    fn default() -> Self {
        Self { backend: "shell".into(), timeout: Duration::from_secs(300),
            max_output_chars: NonZeroUsize::new(16_000).unwrap(),
            description: "Run commands in a persistent bash shell. State, including the current directory and exported environment variables, persists across calls for this agent.".into() }
    }
}

pub struct PersistentBash {
    terminals: TerminalService,
    owner: OwnerId,
    options: BashOptions,
    dialect: Dialect,
    shell: Mutex<Option<SessionId>>,
}

impl PersistentBash {
    pub fn new(
        terminals: TerminalService,
        owner: OwnerId,
        options: BashOptions,
    ) -> Result<Self, ToolError> {
        Self::with_dialect(terminals, owner, options, Dialect::Bash)
    }

    pub fn with_dialect(
        terminals: TerminalService,
        owner: OwnerId,
        options: BashOptions,
        dialect: Dialect,
    ) -> Result<Self, ToolError> {
        if options.backend.trim().is_empty() || options.timeout.is_zero() {
            return Err(ToolError::invalid_args(
                "persistent bash requires a backend and a positive timeout",
            ));
        }
        Ok(Self {
            terminals,
            owner,
            options,
            dialect,
            shell: Mutex::new(None),
        })
    }

    pub fn present_call(input: &Value) -> Option<Value> {
        let command = input.get("command")?.as_str()?;
        Some(json!({"card":"terminal","title":command}))
    }

    pub async fn dispose(&self) -> Result<(), ToolError> {
        let mut shell = self.shell.lock().await;
        self.reset(&mut shell, "tool-bash-persistent disposed")
            .await
    }

    async fn reset(&self, shell: &mut Option<SessionId>, reason: &str) -> Result<(), ToolError> {
        if let Some(id) = *shell
            && self
                .terminals
                .list(&self.owner)
                .iter()
                .any(|session| session.id == id)
        {
            self.terminals
                .kill(&self.owner, id, reason)
                .await
                .map_err(terminal_error)?;
        }
        *shell = None;
        Ok(())
    }

    async fn execute_command(
        &self,
        command: &str,
        context: &ToolContext,
    ) -> Result<String, ToolError> {
        let mut shell = tokio::select! {
            biased;
            () = context.cancelled() => return Err(aborted()),
            shell = self.shell.lock() => shell,
        };
        let expires = Instant::now() + self.options.timeout;
        let token = context.cancellation.child_token();
        let _cancellation = token.clone().drop_guard();
        let deadline = Deadline(tokio::spawn({
            let token = token.clone();
            async move {
                tokio::time::sleep_until(expires).await;
                token.cancel();
            }
        }));

        if shell.is_none() {
            let spawned = self
                .terminals
                .spawn(
                    &self.owner,
                    SpawnRequest {
                        backend: self.options.backend.clone(),
                        name: None,
                        cwd: Some(context.cwd.clone()),
                    },
                    &token,
                )
                .await
                .map_err(terminal_error)?;
            let id = spawned.session.id;
            *shell = Some(id);
            if self.dialect == Dialect::Bash {
                let setup = self.terminals.start_send(
                    &self.owner,
                    id,
                    SendRequest {
                        text: "stty -echo; set +H".into(),
                        submit: true,
                        cancellation: token.clone(),
                    },
                );
                let result = match setup {
                    Ok(operation) => tokio::select! {
                        biased;
                        () = token.cancelled() => { operation.cancel(); Err(aborted()) },
                        result = operation.done() => result.map_err(terminal_error),
                    },
                    Err(error) => Err(terminal_error(error)),
                };
                match result {
                    Ok(result)
                        if result.session_status == Status::Running
                            && result.wait_reason != WaitReason::Timeout => {}
                    result => {
                        self.reset(&mut shell, "persistent bash initialization failed")
                            .await?;
                        return Err(result.err().unwrap_or_else(|| {
                            ToolError::new(
                                "TerminalError",
                                "INIT_REJECTED",
                                "persistent bash shell did not accept initialization",
                            )
                        }));
                    }
                }
            }
        }

        let id = shell.expect("persistent bash has a session");
        let markers = Markers::new(self.dialect, command);
        let reset = self.dialect.reset_message();
        let mut first = true;
        let mut fallback = Output::default();
        loop {
            if token.is_cancelled() {
                break;
            }
            if let Some(Status::Exited { exit_code, signal }) = self
                .terminals
                .list(&self.owner)
                .into_iter()
                .find(|session| session.id == id)
                .map(|session| session.status)
            {
                let rendered = self
                    .capture(id, &markers, &fallback)
                    .unwrap_or_default()
                    .render(self.options.max_output_chars.get());
                self.reset(&mut shell, "persistent bash shell exited")
                    .await?;
                let status = signal
                    .map(|signal| format!("[shell killed by signal: {signal}]"))
                    .or_else(|| exit_code.map(|code| format!("[shell exited: code {code}]")))
                    .unwrap_or_else(|| "[shell exited]".into());
                return Ok([rendered, status, reset.into()]
                    .into_iter()
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            let operation = match self.terminals.start_send(
                &self.owner,
                id,
                SendRequest {
                    text: if first {
                        markers.wrapper.clone()
                    } else {
                        String::new()
                    },
                    submit: first,
                    cancellation: token.clone(),
                },
            ) {
                Ok(operation) => operation,
                Err(error) => {
                    self.reset(&mut shell, "persistent bash send failed")
                        .await?;
                    return Err(terminal_error(error));
                }
            };
            first = false;
            let result = tokio::select! {
                biased;
                () = token.cancelled() => { operation.cancel(); break; },
                result = operation.done() => result,
            };
            let result = match result {
                Ok(result) => result,
                Err(error) => {
                    self.reset(&mut shell, "persistent bash send failed")
                        .await?;
                    return Err(terminal_error(error));
                }
            };
            let delta = operation.read_output();
            if delta.delta.is_empty() {
                fallback.text = result.viewport;
            } else {
                fallback.text.push_str(&delta.delta);
            }
            let trimmed = trim_output(
                &mut fallback.text,
                self.options.max_output_chars.get(),
                markers.reserve(),
            );
            fallback.incomplete |= trimmed || delta.truncated || result.truncated;
            let capture = self.capture(id, &markers, &fallback)?;
            if capture.exit_code.is_some() || result.wait_reason == WaitReason::StdinRead {
                return Ok(capture.render(self.options.max_output_chars.get()));
            }
            tokio::select! {
                () = token.cancelled() => break,
                () = tokio::time::sleep(Duration::from_millis(25)) => {},
            }
        }
        let timed_out = !context.cancellation.is_cancelled() && Instant::now() >= expires;
        let partial = self
            .capture(id, &markers, &fallback)
            .unwrap_or_default()
            .render(self.options.max_output_chars.get());
        self.reset(
            &mut shell,
            if timed_out {
                "persistent bash command timed out"
            } else {
                "persistent bash command aborted"
            },
        )
        .await?;
        drop(deadline);
        if timed_out {
            let seconds = self.options.timeout.as_secs_f64().round();
            let output = if partial.is_empty() {
                "[Command timed out or OOM]".into()
            } else {
                format!("{partial}\n[Command timed out or OOM]")
            };
            Ok(format!(
                "Your command timed out after {seconds} seconds or experienced an OOM error. Below is partial output:\n{output}\n{reset}"
            ))
        } else {
            Err(aborted())
        }
    }

    fn capture(
        &self,
        id: SessionId,
        markers: &Markers,
        fallback: &Output,
    ) -> Result<Output, ToolError> {
        let mut offset = 0;
        let mut pages = Vec::new();
        let mut retained = 0;
        let mut truncated = false;
        let limit = self
            .options
            .max_output_chars
            .get()
            .saturating_add(markers.reserve());
        loop {
            let page = self
                .terminals
                .read(
                    &self.owner,
                    id,
                    ReadRequest {
                        offset: Some(offset),
                        count: Some(1000),
                    },
                )
                .map_err(terminal_error)?;
            truncated |= page.truncated;
            retained += page.text.len();
            let has_start = page.text.contains(&markers.start);
            pages.push(page.text);
            if has_start || page.line_end <= offset || page.line_end >= page.total_lines {
                break;
            }
            if retained >= limit {
                truncated = true;
                break;
            }
            offset = page.line_end;
        }
        let text = pages.into_iter().rev().collect::<Vec<_>>().join("\n");
        Ok(markers.capture(&text, truncated, fallback))
    }
}

struct Deadline(tokio::task::JoinHandle<()>);
impl Drop for Deadline {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[async_trait]
impl Tool for PersistentBash {
    fn schema(&self) -> ToolSchema {
        canonical_tool_schema(
            self.dialect.name(),
            self.options.description.clone(),
            json!({"type":"object","properties":{"command":{"type":"string",
                "description":format!("The {} command to run. Relative path is preferred in the command.", self.dialect.label())}},
                "required":["command"],"additionalProperties":false}),
        )
    }
    fn output_schema(&self) -> Value {
        json!({"type":"string"})
    }
    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        let command = input
            .get("command")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| ToolError::invalid_args("command must be a non-empty string"))?;
        self.execute_command(command, context)
            .await
            .map(Value::String)
    }
}

fn terminal_error(error: TerminalError) -> ToolError {
    if error.code == "ABORTED" {
        aborted()
    } else {
        ToolError::new("TerminalError", error.code, error.message)
    }
}
fn aborted() -> ToolError {
    ToolError::new("AbortError", "ABORTED", "tool call aborted")
}
