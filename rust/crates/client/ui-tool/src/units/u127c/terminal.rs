//! Pure terminal-card derivation from raw tool call and result fields.

use std::collections::BTreeMap;
use std::rc::Rc;

use regex::Regex;
use serde_json::Value;

use crate::units::u127a::{self, ToolCallBlock};
use crate::units::u127b::{
    Translate, has_spill_notice, is_absolute_workspace_path, recorded_absolute_path,
    resolve_workspace_path, tr_args,
};

/// Terminal block labels localized by the conversation seat.
#[derive(Clone)]
pub struct TerminalBlockLabels {
    /// Command-line accessibility text.
    pub command_line: Rc<dyn Fn(usize) -> String>,
    /// Signal capsule text.
    pub signal: Rc<dyn Fn(&str) -> String>,
    /// Exit-code capsule text.
    pub exit_code: Rc<dyn Fn(i64) -> String>,
    /// Missing-exit-code text.
    pub no_exit_code: String,
    /// Running state.
    pub running: String,
    /// Failed state.
    pub failed: String,
    /// Done state.
    pub done: String,
    /// Copy label.
    pub copy: String,
    /// Copied label.
    pub copied: String,
    /// No-output label.
    pub no_output: String,
    /// Collapse accessibility label.
    pub collapse_aria: String,
    /// Collapse label.
    pub collapse: String,
    /// Expand accessibility label.
    pub expand_aria: Rc<dyn Fn(usize) -> String>,
    /// Expand label.
    pub expand: Rc<dyn Fn(usize) -> String>,
}

fn interpolate(t: &Translate, key: &str, entries: &[(&str, String)]) -> String {
    let args = entries
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    t(key, &args)
}

/// Build the terminal-block display copy from the conversation locale seat.
pub fn terminal_block_labels(t: &Translate) -> TerminalBlockLabels {
    let static_empty = BTreeMap::new();
    let command_t = t.clone();
    let signal_t = t.clone();
    let exit_t = t.clone();
    let expand_aria_t = t.clone();
    let expand_t = t.clone();
    TerminalBlockLabels {
        command_line: Rc::new(move |line| {
            interpolate(
                &command_t,
                "terminal.commandLine",
                &[("n", line.to_string())],
            )
        }),
        signal: Rc::new(move |signal| {
            interpolate(
                &signal_t,
                "terminal.signal",
                &[("signal", signal.to_string())],
            )
        }),
        exit_code: Rc::new(move |code| {
            interpolate(&exit_t, "terminal.exitCode", &[("code", code.to_string())])
        }),
        no_exit_code: t("terminal.noExitCode", &static_empty),
        running: t("terminal.running", &static_empty),
        failed: t("terminal.failed", &static_empty),
        done: t("terminal.done", &static_empty),
        copy: t("copy", &static_empty),
        copied: t("copied", &static_empty),
        no_output: t("terminal.noOutput", &static_empty),
        collapse_aria: t("terminal.collapseAria", &static_empty),
        collapse: t("collapse", &static_empty),
        expand_aria: Rc::new(move |hidden| {
            interpolate(
                &expand_aria_t,
                "terminal.expandAria",
                &[("n", hidden.to_string())],
            )
        }),
        expand: Rc::new(move |hidden| {
            interpolate(
                &expand_t,
                "terminal.expandRest",
                &[("n", hidden.to_string())],
            )
        }),
    }
}

/// Locale-neutral terminal card copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalCopy {
    /// Verbatim shell command and optional description.
    Shell {
        /// Command text.
        command: String,
        /// Model-authored description.
        description: Option<String>,
    },
    /// Input sent to a persistent terminal session.
    TerminalSend {
        /// Input text.
        text: String,
        /// Terminal session id.
        session_id: String,
    },
}

/// Locale-neutral props a terminal primitive draws.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCardProps {
    /// Working directory display label.
    pub cwd: Option<String>,
    /// Output without the terminal status marker.
    pub output: Option<String>,
    /// Exit code; `Some(None)` is the explicit recorded null code.
    pub exit_code: Option<Option<i64>>,
    /// Terminating signal.
    pub signal: Option<String>,
    /// Whether still running.
    pub running: bool,
    /// Background job launch.
    pub background: bool,
}

/// The terminal-card data owned by this derivation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCardModel {
    /// Primitive display props.
    pub card: TerminalCardProps,
    /// Verbatim or semantic input copy.
    pub copy: TerminalCopy,
}

/// Terminal props and description ready for rendering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalizedTerminalCardModel {
    /// Command text after locale resolution.
    pub command: String,
    /// Primitive display props.
    pub card: TerminalCardProps,
    /// Localized or verbatim description.
    pub description: Option<String>,
}

/// Resolve locale-owned terminal-send copy while preserving shell data verbatim.
pub fn localize_terminal_card_model(
    model: &TerminalCardModel,
    t: &Translate,
) -> LocalizedTerminalCardModel {
    match &model.copy {
        TerminalCopy::Shell {
            command,
            description,
        } => LocalizedTerminalCardModel {
            command: command.clone(),
            card: model.card.clone(),
            description: description.clone(),
        },
        TerminalCopy::TerminalSend { text, session_id } => LocalizedTerminalCardModel {
            command: if text.is_empty() {
                tr_args(t, "terminal.sendInput", &[])
            } else {
                text.clone()
            },
            card: model.card.clone(),
            description: Some(tr_args(
                t,
                "terminal.session",
                &[("sessionId", session_id.clone())],
            )),
        },
    }
}

/// Whether a settled terminal card reports a failing exit.
pub fn terminal_failed(model: &TerminalCardModel) -> bool {
    !model.card.running
        && (model.card.exit_code.is_some_and(|code| code != Some(0)) || model.card.signal.is_some())
}

/// Localize a settled foreground command's exit status without inventing one.
pub fn terminal_exit_label(model: Option<&TerminalCardModel>, t: &Translate) -> Option<String> {
    let model = model?;
    if model.card.background || !terminal_failed(model) {
        return None;
    }
    if let Some(signal) = &model.card.signal {
        return Some(tr_args(t, "terminal.signal", &[("signal", signal.clone())]));
    }
    match model.card.exit_code {
        None | Some(None) => Some(tr_args(t, "terminal.noExitCode", &[])),
        Some(Some(code)) => Some(tr_args(
            t,
            "terminal.exitCode",
            &[("code", code.to_string())],
        )),
    }
}

fn collapse(body: &str, rooted: bool, separator: &str) -> String {
    let mut kept = Vec::<&str>::new();
    for segment in body.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if kept.last().is_some_and(|last| *last != "..") {
                kept.pop();
            } else if !rooted {
                kept.push(segment);
            }
            continue;
        }
        kept.push(segment);
    }
    kept.join(separator)
}

/// Collapse `.` and `..` path segments while preserving separator style.
pub fn normalize_segments(path: &str) -> String {
    let needs = path
        .split(['/', '\\'])
        .any(|segment| segment == "." || segment == "..");
    if !needs {
        return path.to_string();
    }
    let unc = Regex::new(r"^[/\\]{2}([^/\\]+)[/\\]+([^/\\]+)").ok();
    if let Some(captures) = unc.and_then(|regex| regex.captures(path)) {
        let whole = captures.get(0).expect("whole match");
        let server = captures.get(1).expect("server").as_str();
        let share = captures.get(2).expect("share").as_str();
        let root = format!("\\\\{server}\\{share}");
        let rest = collapse(&path[whole.end()..], true, "/");
        return if rest.is_empty() {
            root
        } else {
            format!("{root}\\{rest}")
        };
    }
    let backslashed = path.contains('\\') && !path.contains('/');
    let separator = if backslashed { "\\" } else { "/" };
    let rooted = path.starts_with(['/', '\\']);
    let drive = if path.len() >= 2
        && path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1] == b':'
    {
        &path[..2]
    } else {
        ""
    };
    let body = collapse(&path[drive.len()..], rooted || !drive.is_empty(), separator);
    let leading = if rooted { separator } else { "" };
    if drive.is_empty() {
        format!("{leading}{body}")
    } else {
        format!("{drive}{}{body}", if rooted { leading } else { separator })
    }
}

/// Resolve a shell workdir for display.
pub fn resolve_terminal_cwd(workdir: Option<&str>, session_cwd: Option<&str>) -> Option<String> {
    match workdir.filter(|workdir| !workdir.is_empty()) {
        None => session_cwd.map(str::to_string),
        Some(workdir) => match session_cwd.filter(|cwd| !cwd.is_empty()) {
            None => Some(normalize_segments(workdir)),
            Some(cwd) => Some(normalize_segments(&resolve_workspace_path(
                Some(cwd),
                workdir,
            ))),
        },
    }
}

#[derive(Clone, Debug)]
struct ShellCall {
    command: String,
    description: Option<String>,
    workdir: Option<String>,
    persistent: bool,
    background: bool,
}

fn finite_positive_number(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|value| value.is_finite() && value > 0.0)
}

fn shell_call(name: &str, args: &serde_json::Map<String, Value>) -> Option<ShellCall> {
    if name != "bash" && name != "pwsh" {
        return None;
    }
    let command = args.get("command")?.as_str()?;
    if command.trim().is_empty() {
        return None;
    }
    if let Some(timeout) = args.get("timeoutMs")
        && !finite_positive_number(timeout)
    {
        return None;
    }
    if let Some(workdir) = args.get("workdir")
        && !workdir.is_string()
    {
        return None;
    }
    if let Some(background) = args.get("run_in_background")
        && !background.is_boolean()
    {
        return None;
    }
    let background = args.get("run_in_background").and_then(Value::as_bool) == Some(true);
    if !args.contains_key("description") {
        return Some(ShellCall {
            command: command.to_string(),
            description: None,
            workdir: None,
            persistent: true,
            background: false,
        });
    }
    let description = args.get("description")?.as_str()?;
    if description.trim().is_empty() {
        return None;
    }
    Some(ShellCall {
        command: command.to_string(),
        description: Some(description.to_string()),
        workdir: args
            .get("workdir")
            .and_then(Value::as_str)
            .map(str::to_string),
        persistent: false,
        background,
    })
}

#[derive(Clone, Debug)]
struct TerminalSendCall {
    text: String,
    session_id: String,
    background: bool,
}

fn terminal_send_call(
    name: &str,
    args: &serde_json::Map<String, Value>,
) -> Option<TerminalSendCall> {
    if name != "terminal_send" {
        return None;
    }
    let session_id = args.get("sessionId")?.as_str()?;
    let text = args.get("text")?.as_str()?;
    if session_id.is_empty() {
        return None;
    }
    if let Some(submit) = args.get("submit")
        && !submit.is_boolean()
    {
        return None;
    }
    if let Some(background) = args.get("run_in_background")
        && !background.is_boolean()
    {
        return None;
    }
    Some(TerminalSendCall {
        text: text.to_string(),
        session_id: session_id.to_string(),
        background: args.get("run_in_background").and_then(Value::as_bool) == Some(true),
    })
}

/// Identify a background shell launch whose result acknowledges a job.
pub fn is_background_shell_call(block: &ToolCallBlock) -> bool {
    u127a::parsed_tool_call(block)
        .and_then(|parsed| shell_call(&parsed.name, &parsed.args))
        .is_some_and(|call| call.background)
}

/// Identify a settled root call from a persistent shell tool.
pub fn is_settled_persistent_shell_call(block: &ToolCallBlock) -> bool {
    let ToolCallBlock::Result(result) = block else {
        return false;
    };
    if result.parent_call_id.is_some() {
        return false;
    }
    u127a::parsed_tool_call(block)
        .and_then(|parsed| shell_call(&parsed.name, &parsed.args))
        .is_some_and(|call| call.persistent)
}

/// Identify a settled foreground shell preview whose spill footer can hide the exit marker.
pub fn is_spilled_shell_call(block: &ToolCallBlock) -> bool {
    let ToolCallBlock::Result(result) = block else {
        return false;
    };
    let Some(parsed) = u127a::parsed_tool_call(block) else {
        return false;
    };
    let Some(call) = shell_call(&parsed.name, &parsed.args) else {
        return false;
    };
    if call.background {
        return false;
    }
    u127a::single_result_text(result).is_some_and(has_spill_notice)
}

fn parse_exit_status(text: &str) -> (String, Option<Option<i64>>, Option<String>) {
    let signal = Regex::new(r"\n\[killed by signal: ([^\]\n]+)\]$").expect("static regex");
    if let Some(captures) = signal.captures(text) {
        let whole = captures.get(0).expect("whole match");
        return (
            text[..whole.start()].to_string(),
            None,
            Some(captures.get(1).expect("signal").as_str().to_string()),
        );
    }
    let exit = Regex::new(r"\n\[exit code: (-?\d+|null)\]$").expect("static regex");
    if let Some(captures) = exit.captures(text) {
        let whole = captures.get(0).expect("whole match");
        let raw = captures.get(1).expect("exit").as_str();
        let code = if raw == "null" {
            None
        } else {
            raw.parse::<i64>().ok()
        };
        return (text[..whole.start()].to_string(), Some(code), None);
    }
    (text.to_string(), Some(Some(0)), None)
}

enum TerminalCall {
    Shell(ShellCall),
    TerminalSend(TerminalSendCall),
}

/// Derive terminal props for supported shell and terminal-send calls.
pub fn terminal_card_model(
    block: &ToolCallBlock,
    session_cwd: Option<&str>,
) -> Option<TerminalCardModel> {
    let parsed = u127a::parsed_tool_call(block)?;
    let call = if let Some(call) = shell_call(&parsed.name, &parsed.args) {
        TerminalCall::Shell(call)
    } else if let Some(call) = terminal_send_call(&parsed.name, &parsed.args) {
        TerminalCall::TerminalSend(call)
    } else {
        return None;
    };
    if matches!(&call, TerminalCall::TerminalSend(send) if send.background) {
        return None;
    }
    let copy = match &call {
        TerminalCall::Shell(shell) => TerminalCopy::Shell {
            command: shell.command.clone(),
            description: shell.description.clone(),
        },
        TerminalCall::TerminalSend(send) => TerminalCopy::TerminalSend {
            text: send.text.clone(),
            session_id: send.session_id.clone(),
        },
    };
    let workdir = match &call {
        TerminalCall::Shell(shell) => shell.workdir.clone(),
        TerminalCall::TerminalSend(_) => None,
    };
    let absolute_request_cwd = workdir
        .as_deref()
        .filter(|workdir| is_absolute_workspace_path(workdir))
        .map(normalize_segments);
    let cwd = match block {
        ToolCallBlock::Result(result) => recorded_absolute_path(result.meta.as_ref(), "cwd")
            .or_else(|| {
                if matches!(call, TerminalCall::Shell(_)) && result.parent_call_id.is_none() {
                    resolve_terminal_cwd(workdir.as_deref(), session_cwd)
                } else {
                    absolute_request_cwd.clone()
                }
            }),
        ToolCallBlock::Running(_) => absolute_request_cwd.clone(),
    };
    if !block.is_result() {
        let background = matches!(&call, TerminalCall::Shell(shell) if shell.background);
        return Some(TerminalCardModel {
            copy,
            card: TerminalCardProps {
                cwd,
                output: None,
                exit_code: None,
                signal: None,
                running: true,
                background,
            },
        });
    }
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error
        || matches!(&call, TerminalCall::Shell(shell) if shell.persistent)
        || is_spilled_shell_call(block)
    {
        return None;
    }
    if let TerminalCall::Shell(shell) = &call
        && shell.background
    {
        return Some(TerminalCardModel {
            copy,
            card: TerminalCardProps {
                cwd,
                output: None,
                exit_code: None,
                signal: None,
                running: false,
                background: true,
            },
        });
    }
    let output = u127a::single_result_text(result)?;
    let (output, exit_code, signal) = if matches!(call, TerminalCall::TerminalSend(_)) {
        (output.to_string(), None, None)
    } else {
        parse_exit_status(output)
    };
    Some(TerminalCardModel {
        copy,
        card: TerminalCardProps {
            cwd,
            output: Some(output),
            exit_code,
            signal,
            running: false,
            background: false,
        },
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::units::u127a::{
        ContentBlock, RunningToolCall, ToolArgs, ToolCallHead, ToolResultNode,
    };

    use super::*;

    fn result(args_raw: &str, text: &str) -> ToolCallBlock {
        ToolCallBlock::Result(ToolResultNode {
            seq: 10,
            time: 2_000,
            call_id: "c1".into(),
            parent_call_id: None,
            name: "bash".into(),
            args: ToolArgs::from_text(args_raw),
            call: Some(ToolCallHead {
                name: "bash".into(),
                args_raw: args_raw.into(),
            }),
            call_time: Some(1_000),
            content: vec![ContentBlock::Text { text: text.into() }],
            is_error: false,
            error: None,
            meta: None,
            sub_calls: Vec::new(),
        })
    }

    fn translator() -> Translate {
        Rc::new(|key: &str, args: &BTreeMap<String, String>| {
            if args.is_empty() {
                key.to_string()
            } else {
                format!("{key}:{args:?}")
            }
        })
    }

    #[test]
    fn normalizes_segments() {
        assert_eq!(normalize_segments("/w/app/.."), "/w");
        assert_eq!(normalize_segments("../elsewhere"), "../elsewhere");
        assert_eq!(normalize_segments("C:\\ws\\app\\.."), "C:\\ws");
        assert_eq!(
            normalize_segments("\\\\server\\share\\app\\.."),
            "\\\\server\\share"
        );
    }

    #[test]
    fn parses_exit_status_and_localizes_failure() {
        let args = r#"{"command":"ls","description":"List"}"#;
        let model =
            terminal_card_model(&result(args, "failed\n[exit code: 2]"), None).expect("card");
        assert_eq!(model.card.output.as_deref(), Some("failed"));
        assert_eq!(model.card.exit_code, Some(Some(2)));
        assert!(terminal_failed(&model));
        assert!(terminal_exit_label(Some(&model), &translator()).is_some());
    }

    #[test]
    fn rejects_spilled_shell_previews() {
        let args = r#"{"command":"ls","description":"List"}"#;
        let notice = "(Omitted 50000 bytes. Full formatted result stored at: /spill/output.txt. Read the file.)";
        let block = result(args, &format!("partial\n\n{notice}"));
        assert!(is_spilled_shell_call(&block));
        assert_eq!(terminal_card_model(&block, None), None);
    }

    #[test]
    fn keeps_running_relative_workdir_unresolved() {
        let args_raw = r#"{"command":"ls","description":"List","workdir":"nested"}"#;
        let block = ToolCallBlock::Running(RunningToolCall {
            call_id: "c1".into(),
            parent_call_id: None,
            name: "bash".into(),
            turn: 1,
            step: 1,
            time: 1_000,
            sub_calls: Vec::new(),
            args: ToolArgs::from_text(args_raw),
            preparing: false,
            args_raw: Some(args_raw.into()),
        });
        let model = terminal_card_model(&block, Some("/a")).expect("card");
        assert_eq!(model.card.cwd, None);
    }
}
