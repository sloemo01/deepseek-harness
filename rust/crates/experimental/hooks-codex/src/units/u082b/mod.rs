//! Rust port of `packages/experimental/hooks-codex` (unit `u082b`).
//!
//! Bridge for unmodified Codex command hooks on harness interception points:
//! five points, regex-only matchers, snake_case payloads without a trailing
//! newline, no hook environment or command substitution, and no pre-tool
//! approval or rewrite path — only blocking decisions are honored. This unit
//! implements the config parsing layer completely; interception wiring is a
//! cross-lane contract documented in the crate README.

use std::collections::HashMap;

use dsh_prelude::serde_json::{Map, Value};

use dsh_experimental_hook_protocol::{CommandHook, MatcherGroup, MatcherMode, matcher_diagnostic};

/// The five Codex hook points this bridge supports.
pub const CODEX_EVENTS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
];

/// A parsed Codex config: event name → its matcher groups (command hooks only).
pub type CodexHookConfig = HashMap<String, Vec<MatcherGroup>>;

/// A skipped non-command (or async) hook, surfaced so the bridge can warn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedHook {
    /// The event the skipped hook was configured on.
    pub event: String,
    /// Why the hook cannot run (`unsupported "<type>" hook`, `async hook`).
    pub reason: String,
}

/// The outcome of parsing one Codex config file.
#[derive(Debug, Default)]
pub struct ParsedCodexConfig {
    /// Runnable per-event groups.
    pub config: CodexHookConfig,
    /// Skipped hooks with their reasons.
    pub skipped: Vec<SkippedHook>,
}

fn as_object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

/// Error for a matcher-bearing runnable group with an invalid regex.
#[derive(Debug)]
pub struct ConfigSyntaxError(pub String);

impl std::fmt::Display for ConfigSyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigSyntaxError {}

/// Parse a wrapped or bare Codex event map. Unknown events and malformed
/// entries are ignored rather than failing boot; unsupported or asynchronous
/// hooks are returned in `skipped`. Matcher fields on UserPromptSubmit and
/// Stop are discarded because those events have no matcher subject. A
/// matcher-bearing runnable group with an invalid regex errors, allowing the
/// bridge to reject the complete config before listener registration.
pub fn parse_codex_config(raw: &Value) -> Result<ParsedCodexConfig, ConfigSyntaxError> {
    let mut config: CodexHookConfig = HashMap::new();
    let mut skipped: Vec<SkippedHook> = Vec::new();
    let root = as_object(raw);
    let hooks_map = root.and_then(|root| {
        root.get("hooks")
            .and_then(as_object)
            .or(Some(root))
    });
    let Some(hooks_map) = hooks_map else {
        return Ok(ParsedCodexConfig { config, skipped });
    };

    for event in CODEX_EVENTS {
        let Some(Value::Array(raw_groups)) = hooks_map.get(*event) else {
            continue;
        };
        let mut groups: Vec<MatcherGroup> = Vec::new();
        for raw_group in raw_groups {
            let Some(group) = as_object(raw_group) else {
                continue;
            };
            let Some(Value::Array(raw_hooks)) = group.get("hooks") else {
                continue;
            };
            let mut commands: Vec<CommandHook> = Vec::new();
            for raw_hook in raw_hooks {
                let Some(hook) = as_object(raw_hook) else {
                    continue;
                };
                let hook_type = hook
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("command");
                if hook_type != "command" {
                    skipped.push(SkippedHook {
                        event: (*event).to_string(),
                        reason: format!("unsupported {hook_type:?} hook"),
                    });
                    continue;
                }
                if hook.get("async").and_then(Value::as_bool) == Some(true) {
                    skipped.push(SkippedHook {
                        event: (*event).to_string(),
                        reason: "async hook".to_string(),
                    });
                    continue;
                }
                let Some(command) = hook.get("command").and_then(Value::as_str) else {
                    continue;
                };
                // Codex accepts `timeout` or the `timeoutSec` alias.
                let timeout = hook
                    .get("timeout")
                    .and_then(Value::as_f64)
                    .or_else(|| hook.get("timeoutSec").and_then(Value::as_f64));
                commands.push(CommandHook {
                    command: command.to_string(),
                    timeout_sec: timeout,
                });
            }
            if commands.is_empty() {
                continue;
            }
            let matcher = if *event == "UserPromptSubmit" || *event == "Stop" {
                None
            } else {
                group
                    .get("matcher")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            if let Some(diagnostic) = matcher_diagnostic(matcher.as_deref(), MatcherMode::Codex) {
                return Err(ConfigSyntaxError(format!(
                    "{diagnostic} on event {}",
                    dsh_prelude::serde_json::to_string(event).unwrap_or_default()
                )));
            }
            groups.push(MatcherGroup {
                matcher,
                hooks: commands,
            });
        }
        if !groups.is_empty() {
            config.insert((*event).to_string(), groups);
        }
    }

    Ok(ParsedCodexConfig { config, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_command_hooks_with_timeout_aliases() {
        let raw = json!({
            "hooks": {
                "PreToolUse": [
                    { "matcher": "tool", "hooks": [
                        { "command": "a.sh", "timeout": 3 },
                        { "command": "b.sh", "timeoutSec": 7 }
                    ] }
                ]
            }
        });
        let parsed = parse_codex_config(&raw).unwrap();
        let hooks = &parsed.config["PreToolUse"][0].hooks;
        assert_eq!(hooks[0].timeout_sec, Some(3.0));
        assert_eq!(hooks[1].timeout_sec, Some(7.0));
    }

    #[test]
    fn async_hooks_are_skipped() {
        let raw = json!({
            "PreToolUse": [
                { "hooks": [
                    { "command": "sync.sh" },
                    { "command": "async.sh", "async": true }
                ] }
            ]
        });
        let parsed = parse_codex_config(&raw).unwrap();
        assert_eq!(parsed.skipped.len(), 1);
        assert_eq!(parsed.skipped[0].reason, "async hook");
        assert_eq!(parsed.config["PreToolUse"][0].hooks.len(), 1);
    }

    #[test]
    fn non_command_hooks_are_skipped() {
        let raw = json!({
            "Stop": [
                { "hooks": [ { "type": "prompt", "command": "x" }, { "command": "y" } ] }
            ]
        });
        let parsed = parse_codex_config(&raw).unwrap();
        assert_eq!(parsed.skipped.len(), 1);
        assert!(parsed.skipped[0].reason.contains("prompt"));
    }

    #[test]
    fn invalid_regex_rejects_config() {
        let raw = json!({
            "PreToolUse": [
                { "matcher": "([", "hooks": [{ "command": "x" }] }
            ]
        });
        assert!(parse_codex_config(&raw).is_err());
    }

    #[test]
    fn regex_matchers_stay_unanchored() {
        // Codex matchers are always regex — even pure word+pipe patterns.
        let raw = json!({
            "PreToolUse": [
                { "matcher": "Write|Edit", "hooks": [{ "command": "x" }] }
            ]
        });
        let parsed = parse_codex_config(&raw).unwrap();
        assert_eq!(
            parsed.config["PreToolUse"][0].matcher.as_deref(),
            Some("Write|Edit")
        );
    }
}
