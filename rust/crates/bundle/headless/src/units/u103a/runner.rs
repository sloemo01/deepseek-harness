//! Session adoption, reasoning rendering, and terminal outcome policy for the
//! one-shot direct Agent driver.

use dsh_prelude::serde_json::Value;

use crate::units::u103a::json_stream::summarize_events;

/// Stable plugin name of the runner row.
pub const RUNNER_PLUGIN_NAME: &str = "headless-runner";
/// Injected core services in declaration order.
pub const RUNNER_INJECT: [&str; 3] = ["agentDefaultModel", "agents", "sessions"];
/// Documents that adoption reads preset fields structurally rather than
/// depending on the preset registry crate (which this bundle does not compose).
pub const ADOPTABLE_HEADER_FIELDS_ARE_STRUCTURAL: bool = true;

/// Runner configuration after Cordis overlays and startup values are merged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeadlessConfig {
    pub task: Option<String>,
    pub session_id: Option<String>,
    pub json: Option<bool>,
    pub permission_mode: Option<String>,
    pub approval_policy: Option<String>,
}

/// Session header fields the runner is allowed to inspect structurally.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdoptableHeader {
    pub cwd: Option<String>,
    pub origin: Option<String>,
    pub agent_preset: Option<String>,
}

/// Compute the current preset projection: creation header advanced by every
/// durable `agent-preset/selected` record.
pub fn current_preset(
    header: &AdoptableHeader,
    events: &[Value],
    session_id: &str,
) -> Result<Option<String>, String> {
    let mut preset = header.agent_preset.clone();
    for event in events {
        if event.get("type").and_then(Value::as_str) != Some("agent-preset/selected") {
            continue;
        }
        let selected = event
            .get("data")
            .and_then(|data| data.get("agentPreset"))
            .and_then(Value::as_str);
        match selected {
            Some(value) if !value.is_empty() => preset = Some(value.to_owned()),
            _ => {
                return Err(format!(
                    "session \"{session_id}\" records a malformed agent-preset/selected event and cannot be adopted"
                ));
            }
        }
    }
    Ok(preset)
}

/// Enforce the one-shot runner's adoption fence. These checks intentionally
/// run both on the pre-resume snapshot and on the leased live log so a racing
/// append cannot silently change the composition being continued.
pub fn assert_adoptable(
    header: &AdoptableHeader,
    events: &[Value],
    session_id: &str,
    cwd: &str,
) -> Result<(), String> {
    if let Some(preset) = current_preset(header, events, session_id)? {
        return Err(format!(
            "session \"{session_id}\" runs under agent preset \"{preset}\", which the one-shot runner does not compose"
        ));
    }
    if header.origin.as_deref() == Some("subagent") {
        return Err(format!(
            "session \"{session_id}\" is a subagent session and cannot be driven directly"
        ));
    }
    let Some(recorded_cwd) = &header.cwd else {
        return Err(format!(
            "session \"{session_id}\" recorded no working directory, so it cannot be adopted"
        ));
    };
    if recorded_cwd != cwd {
        return Err(format!(
            "session \"{session_id}\" was recorded in \"{recorded_cwd}\", not \"{cwd}\""
        ));
    }
    Ok(())
}

/// Validate a configured session id after overlay resolution. CLI parsing
/// performs the same validation earlier, but overlays can bypass the CLI.
pub fn validate_config(config: &HeadlessConfig) -> Result<(), String> {
    if config
        .session_id
        .as_deref()
        .is_some_and(|session_id| session_id.trim().is_empty())
    {
        return Err("headless-runner: sessionId must not be blank".to_owned());
    }
    Ok(())
}

/// Resolve the effective task text. `-` and omission both mean stdin in the
/// original grammar; `None` here represents the already-read stdin contents.
pub fn resolve_task(configured: Option<&str>, stdin: &str) -> Result<String, String> {
    let task = match configured {
        None | Some("-") => stdin.to_owned(),
        Some(task) => task.to_owned(),
    };
    if task.trim().is_empty() {
        Err("a task is required, for example: dsh --profile headless \"run the tests\"".to_owned())
    } else {
        Ok(task)
    }
}

/// Incremental stderr renderer for provider reasoning frames. It closes each
/// open reasoning block exactly once and ensures process output ends at a line
/// boundary even when the final chunk did not.
#[derive(Clone, Debug, Default)]
pub struct ReasoningRenderer {
    open: bool,
    ends_with_newline: bool,
    output: String,
}

impl ReasoningRenderer {
    pub fn new() -> Self {
        Self {
            open: false,
            ends_with_newline: true,
            output: String::new(),
        }
    }

    fn close(&mut self) {
        if !self.open {
            return;
        }
        if !self.ends_with_newline {
            self.output.push('\n');
        }
        self.open = false;
        self.ends_with_newline = true;
    }

    /// Apply one assistant-stream frame shape. Non-reasoning chunks do not
    /// reach stderr, matching the TypeScript runner.
    pub fn apply_frame(&mut self, frame: &Value) {
        match frame.get("type").and_then(Value::as_str) {
            Some("start") | Some("end") => self.close(),
            _ => {
                let Some(chunk) = frame.get("chunk") else {
                    return;
                };
                if chunk.get("type").and_then(Value::as_str) != Some("reasoning") {
                    return;
                }
                if let Some(text) = chunk.get("text").and_then(Value::as_str) {
                    self.open = true;
                    self.ends_with_newline =
                        text.ends_with('\n') || (text.is_empty() && self.ends_with_newline);
                    self.output.push_str(text);
                }
            }
        }
    }

    /// Terminate an unterminated reasoning line. The returned output is the
    /// complete stderr reasoning stream observed so far.
    pub fn finish(mut self) -> String {
        self.close();
        self.output
    }

    pub fn output(&self) -> &str {
        &self.output
    }
}

/// Terminal process decision for one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunExit {
    pub stdout_text: Option<String>,
    pub stderr_diagnostic: Option<String>,
    pub exit_code: i32,
}

/// Derive process-facing output from the durable suffix since run start.
pub fn terminal_exit(events: &[Value], json_mode: bool) -> RunExit {
    let (text, reason) = summarize_events(events);
    let mut diagnostic = None;
    let mut code = 1;
    if let Some(reason) = &reason {
        if reason.get("kind").and_then(Value::as_str) == Some("completed") {
            code = 0;
        }
        if reason.get("kind").and_then(Value::as_str) == Some("error") {
            let error = reason.get("error");
            let error_code = error
                .and_then(|error| error.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("error");
            let message = error
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            diagnostic = Some(format!("dsh: {error_code}: {message}\n"));
        }
    }
    RunExit {
        stdout_text: (!json_mode).then_some(format!("{text}\n")),
        stderr_diagnostic: diagnostic,
        exit_code: code,
    }
}

/// Error rendering shared by runtime failures. JSON mode also writes an error
/// event to stdout; this function returns both process streams' content.
pub fn failure_output(error: &str, json_mode: bool) -> (Option<String>, String) {
    let stdout = json_mode.then(|| {
        crate::units::u103a::json_stream::bound_json_line(&dsh_prelude::serde_json::json!({
            "type": "error",
            "message": error,
        })) + "\n"
    });
    (stdout, format!("dsh: {error}\n"))
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn adoption_rejects_preset_sessions() {
        let header = AdoptableHeader {
            cwd: Some("/repo".into()),
            origin: None,
            agent_preset: Some("standard".into()),
        };
        let error = assert_adoptable(&header, &[], "s", "/repo").unwrap_err();
        assert!(error.contains("agent preset \"standard\""));
    }

    #[test]
    fn selection_events_advance_preset() {
        let header = AdoptableHeader::default();
        let events = vec![json!({"type":"agent-preset/selected","data":{"agentPreset":"minimal"}})];
        assert_eq!(
            current_preset(&header, &events, "s").unwrap(),
            Some("minimal".into())
        );
    }

    #[test]
    fn malformed_selection_is_not_no_preset() {
        let header = AdoptableHeader::default();
        let events = vec![json!({"type":"agent-preset/selected","data":{"agentPreset":null}})];
        assert!(
            current_preset(&header, &events, "s")
                .unwrap_err()
                .contains("malformed")
        );
    }

    #[test]
    fn reasoning_closes_line_once() {
        let mut renderer = ReasoningRenderer::new();
        renderer
            .apply_frame(&json!({"type":"content","chunk":{"type":"reasoning","text":"think"}}));
        renderer.apply_frame(&json!({"type":"end"}));
        assert_eq!(renderer.finish(), "think\n");
    }
}
