//! Event-name patterns and field matchers.

use std::collections::HashSet;

use dsh_prelude::serde_json::Value;

use super::types::{HookMatcher, MatcherScalar, MatcherValue};

/// The events the engine raises on its own, in Claude Code's reference order.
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

/// Mods API call events, in Claude Code's reference order after engine events.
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

/// Every event name a mod may hook: engine events, then mods API calls.
pub fn known_events() -> HashSet<&'static str> {
    ENGINE_EVENTS
        .iter()
        .chain(API_EVENTS.iter())
        .copied()
        .collect()
}

/// Whether a name passed to `on` is an exact event name, `*`, or a `<namespace>.*` glob.
pub fn is_event_pattern(pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(namespace) = pattern.strip_suffix(".*") {
        let prefix = format!("{namespace}.");
        return !namespace.is_empty()
            && known_events()
                .iter()
                .any(|event| event.starts_with(&prefix));
    }
    known_events().contains(pattern)
}

/// Whether a registered pattern selects an event. `*` excludes telemetry.
pub fn event_matches(pattern: &str, event: &str) -> bool {
    if pattern == event {
        return true;
    }
    if pattern == "*" {
        return !event.starts_with("telemetry.");
    }
    pattern
        .strip_suffix(".*")
        .is_some_and(|namespace| event.starts_with(&format!("{namespace}.")))
}

fn scalar_matches(expected: &MatcherScalar, actual: &Value) -> bool {
    match (expected, actual) {
        (MatcherScalar::Null, Value::Null) => true,
        (MatcherScalar::Bool(left), Value::Bool(right)) => left == right,
        (MatcherScalar::Number(left), Value::Number(right)) => right.as_f64() == Some(*left),
        (MatcherScalar::String(left), Value::String(right)) => left == right,
        _ => false,
    }
}

/// Whether one matcher field accepts the event's top-level field.
pub fn value_matches(expected: &MatcherValue, actual: Option<&Value>) -> bool {
    let Some(actual) = actual else { return false };
    match expected {
        MatcherValue::Null => actual.is_null(),
        MatcherValue::Bool(value) => actual.as_bool() == Some(*value),
        MatcherValue::Number(value) => actual.as_f64() == Some(*value),
        MatcherValue::String(value) => actual.as_str() == Some(value.as_str()),
        MatcherValue::Regex(regex) => {
            if let Some(text) = actual.as_str() {
                regex.is_match(text)
            } else if let Some(number) = actual.as_f64() {
                regex.is_match(&number.to_string())
            } else {
                false
            }
        }
        MatcherValue::Many(values) => values.iter().any(|value| scalar_matches(value, actual)),
    }
}

/// Whether every matcher field accepts the event input's field of the same name.
pub fn matcher_matches(matcher: &HookMatcher, input: &Value) -> bool {
    let Some(record) = input.as_object() else {
        return false;
    };
    matcher
        .iter()
        .all(|(field, expected)| value_matches(expected, record.get(field)))
}

/// Render a matcher the way `claude plugin validate` prints it.
pub fn describe_matcher(matcher: Option<&HookMatcher>) -> String {
    let Some(matcher) = matcher else {
        return String::new();
    };
    let fields = matcher
        .iter()
        .map(|(field, value)| {
            let rendered = match value {
                MatcherValue::Null => "null".into(),
                MatcherValue::Bool(value) => value.to_string(),
                MatcherValue::Number(value) => value.to_string(),
                MatcherValue::String(value) => value.clone(),
                MatcherValue::Regex(regex) => regex.display().to_owned(),
                MatcherValue::Many(values) => values
                    .iter()
                    .map(|value| match value {
                        MatcherScalar::Null => "null".into(),
                        MatcherScalar::Bool(value) => value.to_string(),
                        MatcherScalar::Number(value) => value.to_string(),
                        MatcherScalar::String(value) => value.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join("|"),
            };
            format!("{field}={rendered}")
        })
        .collect::<Vec<_>>();
    format!("{{{}}}", fields.join(","))
}

/// The runtime shape of the optional matcher argument: an object, never an array or null.
pub fn is_matcher(value: &Value) -> bool {
    value.as_object().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    use crate::units::u063c::types::MatcherRegex;

    #[test]
    fn event_patterns_follow_claude_code_rules() {
        assert!(is_event_pattern("*"));
        assert!(is_event_pattern("ui.*"));
        assert!(is_event_pattern("ui.render"));
        assert!(!is_event_pattern("missing.event"));
        assert!(event_matches("*", "ui.render"));
        assert!(!event_matches("*", "telemetry.log"));
        assert!(event_matches("telemetry.*", "telemetry.mark"));
    }

    #[test]
    fn matcher_uses_scalar_membership_and_regex() {
        let mut matcher = HookMatcher::new();
        matcher.insert("tool".into(), MatcherValue::from("Bash"));
        matcher.insert(
            "count".into(),
            MatcherValue::Many(vec![MatcherScalar::Number(2.0), MatcherScalar::Number(3.0)]),
        );
        matcher.insert(
            "path".into(),
            MatcherValue::Regex(MatcherRegex::literal(r"/^\/tmp\//").unwrap()),
        );
        assert!(matcher_matches(
            &matcher,
            &json!({"tool":"Bash","count":2,"path":"/tmp/x"})
        ));
        assert!(!matcher_matches(
            &matcher,
            &json!({"tool":"Bash","count":4,"path":"/tmp/x"})
        ));
    }

    #[test]
    fn description_uses_validate_rendering() {
        let mut matcher = HookMatcher::new();
        matcher.insert("ok".into(), MatcherValue::Bool(true));
        matcher.insert(
            "tool".into(),
            MatcherValue::Many(
                vec!["Read".into(), "Bash".into()]
                    .into_iter()
                    .map(MatcherScalar::String)
                    .collect(),
            ),
        );
        let rendered = describe_matcher(Some(&matcher));
        assert!(rendered.starts_with('{') && rendered.ends_with('}'));
        assert!(rendered.contains("ok=true"));
        assert!(rendered.contains("tool=Read|Bash"));
    }
}
