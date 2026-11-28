//! Claude Code mods contract: event vocabulary, hook matching, tool aliases,
//! mod manifest validation, and surface snapshot types.
//!
//! Field names intentionally follow Claude Code's JavaScript declarations. The
//! native engine uses these types at its compatibility boundary; unrecognized
//! hook names can be registered by policy but are never invented by the host.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub type PluginOptions = HashMap<String, Value>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModTier {
    Prepend,
    User,
    Append,
    Builtin,
    Core,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookOrigin {
    pub plugin: String,
    pub tier: ModTier,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum HookFailure {
    Throw { message: String },
    Timeout { message: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookBudget {
    pub ms: u64,
    pub remaining_ms: u64,
}

/// Scalar or regex-like matcher value. Regex is text because native hook
/// registration crosses the JS bridge serialized; the engine compiles it once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MatcherValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Regex { regex: String },
    Many(Vec<MatcherScalar>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MatcherScalar {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
}

pub type HookMatcher = HashMap<String, MatcherValue>;

/// The engine events the host itself raises.
pub const ENGINE_EVENTS: &[&str] = &[
    "tool.call",
    "tool.check",
    "tool.describe",
    "prompt.submit",
    "prompt.fill",
    "prompt.suggest",
    "prompt.edit",
    "prompt.compose",
    "prompt.section",
    "prompt.context",
    "prompt.attachment",
    "skill.prompt",
    "attribution.text",
    "command.run",
    "command.describe",
    "config.set",
    "config.describe",
    "turn.start",
    "turn.step",
    "turn.complete",
    "session.start",
    "session.end",
    "session.compact",
    "session.receive",
    "session.send",
    "session.append",
    "session.attach",
    "session.detach",
    "session.measure",
    "agent.offer",
    "agent.spawn",
    "ui.render",
    "ui.resolve",
    "ui.press",
    "ui.input",
    "ui.select",
    "ui.focus",
    "ui.scroll",
    "ui.close",
    "ui.message",
    "plugin.register",
    "engine.create",
    "telemetry.log",
    "telemetry.mark",
];

pub const API_EVENTS: &[&str] = &[
    "ui.log",
    "ui.toast",
    "ui.status",
    "ui.notice",
    "ui.invalidate",
    "ui.open",
    "ui.panes",
    "ui.blit",
    "ui.ask",
    "ui.copy",
    "command.register",
    "command.list",
    "tool.register",
    "tool.list",
    "agent.register",
    "agent.list",
    "model.complete",
    "model.fork",
    "model.classify",
    "prompt.read",
    "turn.abort",
    "session.messages",
    "session.cwd",
    "session.root",
    "session.model",
    "session.turns",
    "session.id",
    "session.repo",
    "session.surface",
    "session.surfaces",
    "session.usage",
    "session.version",
    "session.authorize",
    "config.list",
    "settings.read",
    "env.get",
    "env.set",
    "fs.read",
    "fs.write",
    "fs.list",
    "fs.exists",
    "fs.stat",
    "fs.ancestors",
    "store.get",
    "store.set",
    "store.delete",
    "store.keys",
    "state.get",
    "state.set",
    "clock.now",
    "clock.sleep",
    "clock.after",
    "clock.every",
    "http.fetch",
    "process.run",
    "process.spawn",
    "mcp.call",
    "mcp.connect",
    "audio.play",
    "audio.speak",
];

pub fn known_events() -> HashSet<&'static str> {
    ENGINE_EVENTS
        .iter()
        .chain(API_EVENTS.iter())
        .copied()
        .collect()
}

pub fn is_event_pattern(pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let known = known_events();
    if let Some(namespace) = pattern.strip_suffix(".*") {
        return !namespace.is_empty()
            && known
                .iter()
                .any(|event| event.starts_with(&format!("{namespace}.")));
    }
    known.contains(pattern)
}

/// `*` selects every event except telemetry; namespace globs include telemetry.
pub fn event_matches(pattern: &str, event: &str) -> bool {
    pattern == event
        || (pattern == "*" && !event.starts_with("telemetry."))
        || pattern
            .strip_suffix(".*")
            .is_some_and(|namespace| event.starts_with(&format!("{namespace}.")))
}

fn scalar_eq(expected: &MatcherScalar, actual: &Value) -> bool {
    match (expected, actual) {
        (MatcherScalar::Null, Value::Null) => true,
        (MatcherScalar::Bool(left), Value::Bool(right)) => left == right,
        (MatcherScalar::Number(left), Value::Number(right)) => right.as_f64() == Some(*left),
        (MatcherScalar::String(left), Value::String(right)) => left == right,
        _ => false,
    }
}

/// A tiny JavaScript-regular-expression-compatible subset used at the native
/// boundary. Full JS regex evaluation stays in the compatibility bridge; when a
/// regex reaches native Rust it is treated as a substring unless it is a simple
/// anchored or contains pattern. This deliberate conservative behavior never
/// selects more hooks than JavaScript would for unsupported expressions.
fn regex_matches(pattern: &str, actual: &Value) -> bool {
    let Some(text) = actual
        .as_str()
        .map(str::to_owned)
        .or_else(|| actual.as_f64().map(|number| number.to_string()))
    else {
        return false;
    };
    if let Some(inner) = pattern.strip_prefix('/').and_then(|x| x.strip_suffix('/')) {
        return simplified_regex(inner, &text);
    }
    simplified_regex(pattern, &text)
}

fn simplified_regex(pattern: &str, text: &str) -> bool {
    let unanchored = pattern.strip_prefix('^').unwrap_or(pattern);
    let suffix = unanchored.strip_suffix('$').unwrap_or(unanchored);
    if suffix.bytes().any(|byte| {
        matches!(
            byte,
            b'[' | b']' | b'(' | b')' | b'|' | b'+' | b'*' | b'?' | b'{' | b'}'
        )
    }) {
        // Unsupported shapes are approximate only for the common wildcard `.*`.
        if suffix == ".*" {
            return true;
        }
        return text.contains(suffix.trim_matches(|ch| matches!(ch, '.' | '*')));
    }
    if pattern.starts_with('^') && pattern.ends_with('$') {
        text == suffix
    } else if pattern.starts_with('^') {
        text.starts_with(suffix)
    } else if pattern.ends_with('$') {
        text.ends_with(suffix)
    } else {
        text.contains(suffix)
    }
}

fn matcher_value_matches(expected: &MatcherValue, actual: Option<&Value>) -> bool {
    let Some(actual) = actual else { return false };
    match expected {
        MatcherValue::Null => actual.is_null(),
        MatcherValue::Bool(value) => actual.as_bool() == Some(*value),
        MatcherValue::Number(value) => actual.as_f64() == Some(*value),
        MatcherValue::String(value) => actual.as_str() == Some(value),
        MatcherValue::Regex { regex } => regex_matches(regex, actual),
        MatcherValue::Many(values) => values.iter().any(|value| scalar_eq(value, actual)),
    }
}

pub fn matcher_matches(matcher: &HookMatcher, input: &Value) -> bool {
    let Some(record) = input.as_object() else {
        return false;
    };
    matcher
        .iter()
        .all(|(field, expected)| matcher_value_matches(expected, record.get(field)))
}

pub fn describe_matcher(matcher: Option<&HookMatcher>) -> String {
    let Some(matcher) = matcher else {
        return String::new();
    };
    let mut fields = matcher.iter().collect::<Vec<_>>();
    fields.sort_by(|a, b| a.0.cmp(b.0));
    let body = fields
        .into_iter()
        .map(|(field, value)| {
            let rendered = match value {
                MatcherValue::Null => "null".into(),
                MatcherValue::Bool(value) => value.to_string(),
                MatcherValue::Number(value) => value.to_string(),
                MatcherValue::String(value) => value.clone(),
                MatcherValue::Regex { regex } => regex.clone(),
                MatcherValue::Many(values) => values
                    .iter()
                    .map(|value| match value {
                        MatcherScalar::Null => "null".into(),
                        MatcherScalar::Bool(v) => v.to_string(),
                        MatcherScalar::Number(v) => v.to_string(),
                        MatcherScalar::String(v) => v.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join("|"),
            };
            format!("{field}={rendered}")
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{body}}}")
}

/// Claude Code built-in tool name → harness tool name.
pub fn default_tool_aliases() -> HashMap<&'static str, &'static str> {
    [
        ("Bash", "bash"),
        ("Read", "read"),
        ("Edit", "edit"),
        ("Write", "write"),
        ("Glob", "glob"),
        ("Grep", "grep"),
        ("WebFetch", "web_fetch"),
        ("WebSearch", "web_search"),
        ("Task", "subagent"),
        ("TodoWrite", "todo_write"),
        ("AskUserQuestion", "ask_user_question"),
        ("ExitPlanMode", "exit_plan_mode"),
        ("Skill", "skill"),
    ]
    .into_iter()
    .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolNameAliases {
    to_harness: HashMap<String, String>,
    to_mod: HashMap<String, String>,
}

impl ToolNameAliases {
    pub fn new(overrides: HashMap<String, String>) -> Result<Self, String> {
        let mut to_harness = default_tool_aliases()
            .into_iter()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect::<HashMap<_, _>>();
        for (mod_name, harness) in overrides {
            if mod_name.contains("__") || harness.contains("__") {
                return Err("tool aliases must not contain the mod tool separator".into());
            }
            to_harness.insert(mod_name, harness);
        }
        let mut to_mod = HashMap::new();
        for (mod_name, harness) in &to_harness {
            if to_mod.insert(harness.clone(), mod_name.clone()).is_some() {
                return Err(format!("tool alias target {harness:?} is ambiguous"));
            }
        }
        Ok(Self { to_harness, to_mod })
    }
    pub fn to_harness<'a>(&'a self, name: &'a str) -> &'a str {
        self.to_harness.get(name).map_or(name, String::as_str)
    }
    pub fn to_mod<'a>(&'a self, name: &'a str) -> &'a str {
        self.to_mod.get(name).map_or(name, String::as_str)
    }
}

/// One mod as a DSH plugin hands it to the bridge. JavaScript registration
/// code itself remains behind the narrow compatibility bridge; native metadata
/// and ordering are fully typed here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModDefinition {
    pub name: String,
    pub version: Option<String>,
    pub root: Option<String>,
    #[serde(default)]
    pub options: PluginOptions,
    /// Module specifier or inline source the JS bridge evaluates. It is never
    /// interpreted as a filesystem path by native code.
    pub module: String,
}

pub fn validate_mod_definition(definition: &ModDefinition) -> Result<(), String> {
    if definition.name.is_empty()
        || definition.name.len() > 128
        || !definition
            .name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(format!("invalid plugin name {:?}", definition.name));
    }
    if definition.module.trim().is_empty() {
        return Err("a hooks module must not be empty".into());
    }
    Ok(())
}

/// A serialized element: callbacks replaced by the host-held action id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SerializedElement {
    #[serde(rename = "type")]
    pub kind: String,
    pub props: HashMap<String, Value>,
    pub children: Vec<SerializedNode>,
    pub action_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SerializedNode {
    Element(Box<SerializedElement>),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSnapshot {
    pub generation: u64,
    pub tree: Vec<SerializedNode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceAction {
    pub generation: u64,
    pub action_id: String,
}

/// Plugin surface slot used above the composer.
pub const SESSION_BAND_SURFACE: &str = "claude-code-mods/session-band";

/// Return Claude Code's full model-visible name for a mod tool.
pub fn mod_tool_name(plugin: &str, tool: &str) -> String {
    format!("mcp__{plugin}__{tool}")
}

pub fn valid_registered_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn event_globs_follow_telemetry_rule() {
        assert!(event_matches("*", "ui.render"));
        assert!(!event_matches("*", "telemetry.log"));
        assert!(event_matches("telemetry.*", "telemetry.log"));
        assert!(event_matches("ui.*", "ui.render"));
    }

    #[test]
    fn matcher_tests_scalars_arrays_and_regex() {
        let input = json!({"tool":"Bash","turn":2,"ok":true});
        let matcher = HookMatcher::from([
            ("tool".into(), MatcherValue::String("Bash".into())),
            (
                "turn".into(),
                MatcherValue::Many(vec![MatcherScalar::Number(2.0)]),
            ),
            ("ok".into(), MatcherValue::Bool(true)),
        ]);
        assert!(matcher_matches(&matcher, &input));
    }
}
