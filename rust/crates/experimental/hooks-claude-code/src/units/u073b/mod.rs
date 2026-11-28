//! Rust port of `packages/experimental/hooks-claude-code` (unit `u073b`).
//!
//! Bridge for unmodified Claude Code command hooks on harness interception
//! points. This unit implements the config parsing layer completely; the
//! interception wiring (agent/tool extension points) is a cross-lane contract
//! documented in the crate README and plugged in through the hook-protocol
//! runner facade.

use std::collections::HashMap;

use dsh_prelude::serde_json::{Map, Value};

use dsh_experimental_hook_protocol::{CommandHook, MatcherGroup, MatcherMode, matcher_diagnostic};

/// The seven Claude Code hook events this bridge supports.
pub const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "Stop",
    "SubagentStart",
    "SubagentStop",
];

/// A parsed CC config: event name → its matcher groups (command hooks only).
pub type ClaudeCodeHookConfig = HashMap<String, Vec<MatcherGroup>>;

/// A skipped non-command hook, surfaced so the bridge can warn about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedHook {
    /// The event the skipped hook was configured on.
    pub event: String,
    /// The unsupported hook type (`prompt`, `agent`, `http`, …).
    pub hook_type: String,
}

/// The outcome of parsing one config file: the runnable groups + what was
/// skipped.
#[derive(Debug, Default)]
pub struct ParsedClaudeConfig {
    /// Runnable per-event groups.
    pub config: ClaudeCodeHookConfig,
    /// Skipped non-command hooks.
    pub skipped: Vec<SkippedHook>,
}

/// Substitution variables applied to each `command` string at parse time.
#[derive(Debug, Default)]
pub struct SubstitutionVars {
    /// Replaces `${CLAUDE_PLUGIN_ROOT}` — the plugin's root dir.
    pub plugin_root: Option<String>,
    /// Replaces `${CLAUDE_PROJECT_DIR}` — the project root.
    pub project_dir: Option<String>,
}

/// Apply `${CLAUDE_PLUGIN_ROOT}` / `${CLAUDE_PROJECT_DIR}` substitution to a
/// command string. A token whose variable is unset stays verbatim.
pub fn substitute_command(command: &str, vars: &SubstitutionVars) -> String {
    let mut out = command.to_string();
    if let Some(plugin_root) = &vars.plugin_root {
        out = out.replace("${CLAUDE_PLUGIN_ROOT}", plugin_root);
    }
    if let Some(project_dir) = &vars.project_dir {
        out = out.replace("${CLAUDE_PROJECT_DIR}", project_dir);
    }
    out
}

fn as_object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

/// Error for a matcher-bearing runnable group with an invalid regex — the
/// bridge rejects the complete config before listener registration.
#[derive(Debug)]
pub struct ConfigSyntaxError(pub String);

impl std::fmt::Display for ConfigSyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigSyntaxError {}

/// Parse either a settings `hooks` value or a bare `hooks.json` event map.
/// Malformed entries are ignored rather than failing boot; unsupported events
/// are ignored before their groups are parsed, non-command hooks are returned
/// in `skipped`, and substitutions are applied to every surviving command.
/// Matcher fields on UserPromptSubmit and Stop are discarded because those
/// events have no matcher subject.
pub fn parse_claude_code_config(
    raw: &Value,
    vars: &SubstitutionVars,
) -> Result<ParsedClaudeConfig, ConfigSyntaxError> {
    let mut config: ClaudeCodeHookConfig = HashMap::new();
    let mut skipped: Vec<SkippedHook> = Vec::new();
    // Accept either `{ hooks: { … } }` (a settings file) or the bare event map.
    let root = as_object(raw);
    let hooks_map = root.and_then(|root| {
        root.get("hooks")
            .and_then(as_object)
            .or(Some(root))
    });
    let Some(hooks_map) = hooks_map else {
        return Ok(ParsedClaudeConfig { config, skipped });
    };

    for event in CLAUDE_EVENTS {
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
                        hook_type: hook_type.to_string(),
                    });
                    continue;
                }
                let Some(command) = hook.get("command").and_then(Value::as_str) else {
                    continue;
                };
                commands.push(CommandHook {
                    command: substitute_command(command, vars),
                    timeout_sec: hook.get("timeout").and_then(Value::as_f64),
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
            if let Some(diagnostic) = matcher_diagnostic(matcher.as_deref(), MatcherMode::ClaudeCode)
            {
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

    Ok(ParsedClaudeConfig { config, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn substitution_replaces_set_variables_only() {
        let vars = SubstitutionVars {
            plugin_root: Some("/plugin".into()),
            project_dir: None,
        };
        assert_eq!(
            substitute_command("${CLAUDE_PLUGIN_ROOT}/run.sh ${CLAUDE_PROJECT_DIR}", &vars),
            "/plugin/run.sh ${CLAUDE_PROJECT_DIR}"
        );
    }

    #[test]
    fn parses_settings_wrapped_config() {
        let raw = json!({
            "hooks": {
                "PreToolUse": [
                    {
                        "matcher": "Write|Edit",
                        "hooks": [
                            { "type": "command", "command": "check.sh", "timeout": 5 }
                        ]
                    }
                ]
            }
        });
        let parsed = parse_claude_code_config(&raw, &SubstitutionVars::default()).unwrap();
        let groups = &parsed.config["PreToolUse"];
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].matcher.as_deref(), Some("Write|Edit"));
        assert_eq!(groups[0].hooks[0].command, "check.sh");
        assert_eq!(groups[0].hooks[0].timeout_sec, Some(5.0));
    }

    #[test]
    fn non_command_hooks_are_skipped_with_type() {
        let raw = json!({
            "SessionStart": [
                { "hooks": [
                    { "type": "prompt", "command": "x" },
                    { "type": "command", "command": "y" }
                ] }
            ]
        });
        let parsed = parse_claude_code_config(&raw, &SubstitutionVars::default()).unwrap();
        assert_eq!(parsed.skipped.len(), 1);
        assert_eq!(parsed.skipped[0].hook_type, "prompt");
        assert_eq!(parsed.config["SessionStart"][0].hooks.len(), 1);
    }

    #[test]
    fn prompt_and_stop_events_drop_matchers() {
        let raw = json!({
            "UserPromptSubmit": [
                { "matcher": "anything", "hooks": [{ "type": "command", "command": "x" }] }
            ],
            "Stop": [
                { "matcher": "anything", "hooks": [{ "type": "command", "command": "x" }] }
            ]
        });
        let parsed = parse_claude_code_config(&raw, &SubstitutionVars::default()).unwrap();
        assert_eq!(parsed.config["UserPromptSubmit"][0].matcher, None);
        assert_eq!(parsed.config["Stop"][0].matcher, None);
    }

    #[test]
    fn invalid_regex_in_runnable_group_rejects_config() {
        let raw = json!({
            "PreToolUse": [
                { "matcher": "([", "hooks": [{ "type": "command", "command": "x" }] }
            ]
        });
        let result = parse_claude_code_config(&raw, &SubstitutionVars::default());
        let error = result.expect_err("invalid matcher rejects the config");
        assert!(error.0.contains("PreToolUse"));
    }

    #[test]
    fn malformed_entries_are_ignored() {
        let raw = json!({
            "PreToolUse": [
                42,
                { "hooks": "not-an-array" },
                { "hooks": [{ "type": "command" }] },
                { "hooks": [{ "type": "command", "command": "valid" }] }
            ],
            "UnknownEvent": [
                { "hooks": [{ "type": "command", "command": "never read" }] }
            ]
        });
        let parsed = parse_claude_code_config(&raw, &SubstitutionVars::default()).unwrap();
        assert_eq!(parsed.config.len(), 1);
        assert_eq!(parsed.config["PreToolUse"][0].hooks[0].command, "valid");
    }

    #[test]
    fn bare_event_map_without_hooks_wrapper_parses() {
        let raw = json!({
            "PostToolUse": [
                { "matcher": "*", "hooks": [{ "command": "x" }] }
            ]
        });
        let parsed = parse_claude_code_config(&raw, &SubstitutionVars::default()).unwrap();
        // A hook object without `type` is a command hook by default.
        assert_eq!(parsed.config["PostToolUse"][0].hooks.len(), 1);
    }
}
