//! Shell-row helpers missing from the already-ported terminal card core.
//!
//! The core card narrowing lives in `u127a`; this module owns the row-facing
//! classification/localization helpers from `terminal-card-model.ts` and the
//! browser-safe spill-notice recognizer they depend on.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::Value;

use crate::units::u127a::{
    TerminalCardModel, TerminalCopy, ToolCallBlock, parsed_tool_call, single_result_text,
    terminal_failed,
};

use super::ask::ConversationTranslate;

fn tr(t: &ConversationTranslate, key: &str, args: &[(&str, String)]) -> String {
    let args = args
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    t(key, &args)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ShellCallFacts {
    persistent: bool,
    background: bool,
}

fn shell_call_facts(name: &str, args: &serde_json::Map<String, Value>) -> Option<ShellCallFacts> {
    if name != "bash" && name != "pwsh" {
        return None;
    }
    let command = args.get("command")?.as_str()?;
    if command.trim().is_empty() {
        return None;
    }
    if let Some(timeout) = args.get("timeoutMs")
        && !timeout
            .as_f64()
            .is_some_and(|timeout| timeout.is_finite() && timeout > 0.)
    {
        return None;
    }
    if args.contains_key("workdir") && !args.get("workdir").is_some_and(Value::is_string) {
        return None;
    }
    if args.contains_key("run_in_background")
        && !args.get("run_in_background").is_some_and(Value::is_boolean)
    {
        return None;
    }
    let background = args.get("run_in_background").and_then(Value::as_bool) == Some(true);
    if !args.contains_key("description") {
        return Some(ShellCallFacts {
            persistent: true,
            background: false,
        });
    }
    let description = args.get("description")?.as_str()?;
    if description.trim().is_empty() {
        return None;
    }
    Some(ShellCallFacts {
        persistent: false,
        background,
    })
}

/// Identify a background shell launch whose result acknowledges a job, not its exit.
pub fn is_background_shell_call(block: &ToolCallBlock) -> bool {
    parsed_tool_call(block)
        .and_then(|call| shell_call_facts(&call.0, &call.1))
        .is_some_and(|facts| facts.background)
}

/// Identify a settled root call from the persistent Bash or PowerShell tool.
pub fn is_settled_persistent_shell_call(block: &ToolCallBlock) -> bool {
    let ToolCallBlock::Result(result) = block else {
        return false;
    };
    if result.parent_call_id.is_some() {
        return false;
    }
    parsed_tool_call(block)
        .and_then(|call| shell_call_facts(&call.0, &call.1))
        .is_some_and(|facts| facts.persistent)
}

fn is_omission(text: &str) -> bool {
    let mut text = text;
    if let Some(index) = text.rfind(" images.") {
        let prefix = &text[..index];
        if let Some(start) = prefix.rfind(" Omitted ") {
            let number = &prefix[start + " Omitted ".len()..];
            if number.bytes().all(|byte| byte.is_ascii_digit())
                && !number.is_empty()
                && !number.starts_with('0')
            {
                text = &text[..start];
            }
        }
    }
    if text.is_empty() || text == "More bytes were omitted." {
        return true;
    }
    let Some(count) = text
        .strip_prefix("Omitted ")
        .and_then(|rest| rest.strip_suffix(" bytes."))
    else {
        return false;
    };
    !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit())
}

/// Recognize a final spill-policy notice in persisted text, including
/// notice-only output. This is a text-convention recognizer, not an origin
/// authentication mechanism.
pub fn has_spill_notice(text: &str) -> bool {
    const OPEN: &str = "(";
    const CLOSE: &str = ")";
    const LOCATION: &str = " Full formatted result stored at: ";
    const GUIDANCE_SEPARATOR: &str = ". ";
    const SEPARATOR: &str = "\n\n";
    if !text.ends_with(CLOSE) {
        return false;
    }
    let mut start = 0usize;
    loop {
        let needle = format!("{SEPARATOR}{OPEN}");
        let next = text[start..].find(&needle).map(|index| start + index);
        let end = next.unwrap_or_else(|| text.len().saturating_sub(CLOSE.len()));
        if end < start {
            return false;
        }
        let candidate = &text[start..end];
        if candidate.starts_with(OPEN)
            && let Some(location) = candidate[OPEN.len()..]
                .find(LOCATION)
                .map(|i| i + OPEN.len())
            && is_omission(&candidate[OPEN.len()..location])
        {
            return text[start + location + LOCATION.len()..].contains(GUIDANCE_SEPARATOR);
        }
        let Some(next) = next else {
            return false;
        };
        start = next + SEPARATOR.len();
    }
}

/// Identify a settled foreground shell preview whose spill footer can hide the
/// exit marker.
pub fn is_spilled_shell_call(block: &ToolCallBlock) -> bool {
    let ToolCallBlock::Result(result) = block else {
        return false;
    };
    let Some(parsed) = parsed_tool_call(block) else {
        return false;
    };
    let Some(facts) = shell_call_facts(&parsed.0, &parsed.1) else {
        return false;
    };
    if facts.background {
        return false;
    }
    single_result_text(result).is_some_and(has_spill_notice)
}

/// Locale-resolved terminal copy used by the Bash row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalizedTerminalCardModel {
    /// Command or input line to display.
    pub command: String,
    /// Optional description shown in the collapsed row.
    pub description: Option<String>,
}

/// Resolve locale-owned `terminal_send` copy while preserving shell command
/// and model-authored description verbatim.
pub fn localize_terminal_card_model(
    model: &TerminalCardModel,
    t: &ConversationTranslate,
) -> LocalizedTerminalCardModel {
    match &model.copy {
        TerminalCopy::Shell {
            command,
            description,
        } => LocalizedTerminalCardModel {
            command: command.clone(),
            description: description.clone(),
        },
        TerminalCopy::TerminalSend { text, session_id } => LocalizedTerminalCardModel {
            command: if text.is_empty() {
                tr(t, "terminal.sendInput", &[])
            } else {
                text.clone()
            },
            description: Some(tr(
                t,
                "terminal.session",
                &[("sessionId", session_id.clone())],
            )),
        },
    }
}

/// Localize a settled foreground command's exit status without inventing a code.
pub fn terminal_exit_label(
    model: Option<&TerminalCardModel>,
    t: &ConversationTranslate,
) -> Option<String> {
    let model = model?;
    if model.card.background == Some(true) || !terminal_failed(model) {
        return None;
    }
    if let Some(signal) = &model.card.signal {
        return Some(tr(t, "terminal.signal", &[("signal", signal.clone())]));
    }
    match model.card.exit_code {
        Some(Some(code)) => Some(tr(t, "terminal.exitCode", &[("code", code.to_string())])),
        Some(None) => Some(tr(t, "terminal.noExitCode", &[])),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_exact_unknown_and_notice_only_spill_footers() {
        assert!(has_spill_notice(
            "preview\n\n(Omitted 12 bytes. Full formatted result stored at: /tmp/x. Read it.)"
        ));
        assert!(has_spill_notice(
            "(More bytes were omitted. Full formatted result stored at: spill. Use read.)"
        ));
        assert!(!has_spill_notice(
            "(Omitted x bytes. Full formatted result stored at: x. y.)"
        ));
        assert!(!has_spill_notice("ordinary output"));
    }
}
