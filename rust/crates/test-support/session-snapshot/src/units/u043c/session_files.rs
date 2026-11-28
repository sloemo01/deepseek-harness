//! Cross-lane facade: session-fixture filename vocabulary from
//! `session-files.ts` plus typed identity redaction from `identity.ts`.
//!
//! INTEGRATION NOTE: both source modules belong to other migration lanes.
//! These are exact narrow ports of the surface `suite.ts` consumes; replace
//! with the owning crate's API when it lands.

use regex::Regex;
use serde_json::Value;

use super::jsjson::{is_record, parse_json, to_js_json};
use super::normalize::OrderedStringMap;

/// The logical Session format generation current writers stamp.
///
/// Mirrors `SESSION_FORMAT_VERSION` in `@deepseek-ai/dsh-session` (value 4 at
/// the oracle base revision); the owning session lane owns the canonical
/// constant.
pub const SESSION_FORMAT_VERSION: u64 = 4;

fn fixture_file_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^session(?:\.([1-9]\d*))?(?:\.v([1-9]\d*))?\.jsonl$").expect("fixture regex")
    })
}

/// One canonical recorded-session fixture filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFixtureFile {
    /// Parent is `0`; positive values are child/ordinal slots.
    pub index: u64,
    /// Physical Session format generation; zero is encoded by omission.
    pub version: u64,
    /// Canonical filename.
    pub name: String,
}

/// Return the canonical fixture filename for one parent/ordinal and generation.
pub fn session_fixture_name(index: u64, version: u64) -> String {
    let ordinal = if index == 0 {
        String::new()
    } else {
        format!(".{index}")
    };
    let generation = if version == 0 {
        String::new()
    } else {
        format!(".v{version}")
    };
    format!("session{ordinal}{generation}.jsonl")
}

/// Parse one canonical recorded-session fixture filename.
///
/// Panics with the oracle's error on malformed `session*.jsonl` names.
pub fn parse_session_fixture_name(name: &str) -> Option<SessionFixtureFile> {
    let Some(captures) = fixture_file_regex().captures(name) else {
        if name.starts_with("session") && name.ends_with(".jsonl") {
            panic!("invalid session fixture name: {name}");
        }
        return None;
    };
    let index = captures
        .get(1)
        .map(|m| m.as_str().parse::<u64>().expect("small ordinal"))
        .unwrap_or(0);
    let version = captures
        .get(2)
        .map(|m| m.as_str().parse::<u64>().expect("small generation"))
        .unwrap_or(0);
    Some(SessionFixtureFile {
        index,
        version,
        name: name.to_string(),
    })
}

/// Select the highest generation for every parent/ordinal fixture role.
pub fn session_fixture_files(names: &[String]) -> Vec<SessionFixtureFile> {
    let mut selected: Vec<SessionFixtureFile> = Vec::new();
    let mut identities: Vec<String> = Vec::new();
    for name in names {
        let Some(fixture) = parse_session_fixture_name(name) else {
            continue;
        };
        let identity = format!("{}/{}", fixture.index, fixture.version);
        if identities.contains(&identity) {
            panic!("duplicate session fixture generation: {name}");
        }
        identities.push(identity);
        match selected
            .iter()
            .position(|existing| existing.index == fixture.index)
        {
            None => selected.push(fixture),
            Some(position) => {
                if fixture.version > selected[position].version {
                    selected[position] = fixture;
                }
            }
        }
    }
    if !selected.iter().any(|fixture| fixture.index == 0) {
        panic!("missing parent session fixture");
    }
    selected.sort_by_key(|fixture| fixture.index);
    for (offset, fixture) in selected.iter().enumerate() {
        if fixture.index != offset as u64 {
            panic!(
                "session fixture roles must be contiguous: expected index {offset}, found {}",
                fixture.name
            );
        }
    }
    selected
}

/// Validate and order a scenario directory's selected Session fixture filenames.
pub fn session_fixture_names(names: &[String]) -> Vec<String> {
    session_fixture_files(names)
        .into_iter()
        .map(|file| file.name)
        .collect()
}

/// Read the declared physical generation from one Session JSONL header.
pub fn session_header_version(content: &str, label: &str) -> u64 {
    let Some(line) = content
        .split(['\n', '\r'])
        .filter(|candidate| !candidate.trim().is_empty())
        .map(str::trim_end)
        .next()
    else {
        panic!("{label}: session fixture is empty");
    };
    let value: Value = serde_json::from_str(line)
        .unwrap_or_else(|error| panic!("{label}: session header contains invalid JSON: {error}"));
    if !value.is_object() || value.get("type").and_then(Value::as_str) != Some("session") {
        panic!("{label}: first record must be a Session header");
    }
    let version = value.get("version").and_then(Value::as_f64);
    match version {
        Some(number) if super::jsjson::is_safe_integer(number) && number >= 0.0 => number as u64,
        _ => panic!("{label}: Session header version must be a non-negative safe integer"),
    }
}

/// Require one fixture's canonical filename generation to equal its header.
pub fn assert_session_fixture_version(name: &str, content: &str) -> u64 {
    let Some(fixture) = parse_session_fixture_name(name) else {
        panic!("not a session fixture name: {name}");
    };
    if let Some(first) = content
        .split('\n')
        .find(|candidate| !candidate.trim().is_empty())
    {
        if let Ok(projected) = serde_json::from_str::<Value>(first) {
            if projected.is_object()
                && projected.get("type").and_then(Value::as_str) == Some("session")
                && !projected
                    .as_object()
                    .expect("object")
                    .contains_key("version")
            {
                if fixture.version != 0 {
                    panic!("{name}: a versionless projected Session header is format v0");
                }
                return 0;
            }
        }
    }
    let header_version = session_header_version(content, name);
    if header_version != fixture.version {
        panic!(
            "{name}: filename declares Session format v{}, header declares v{header_version}",
            fixture.version
        );
    }
    header_version
}

// ---- identity redaction (identity.ts) ----

fn uuid_fragment_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap()
    })
}

fn canonical_token_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\{\{(session|message|approval|workflow|command|rpc|retry|id):([1-9]\d*)\}\}$")
            .unwrap()
    })
}

fn as_message_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bas message ([0-9a-f-]{36})\b").unwrap())
}

fn anonymous_user_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bAnonymous user: ([0-9a-f-]{36})\b").unwrap())
}

fn redacted_candidate(value: &str) -> bool {
    lazy_short_job().is_match(value)
        || uuid_fragment_regex().is_match(value)
        || Regex::new(r"^\{\{(?:sessionId|messageId)\}\}$")
            .unwrap()
            .is_match(value)
        || canonical_token_regex().is_match(value)
}

fn lazy_short_job() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)-[0-9a-f]{16}$").unwrap())
}

fn message_id(value: &Value) -> Option<&str> {
    if !is_record(value)
        || !value.get("id").is_some_and(Value::is_string)
        || !value.get("role").is_some_and(Value::is_string)
        || !value.get("content").is_some_and(Value::is_array)
        || !value.get("source").is_some_and(|source| is_record(source))
    {
        return None;
    }
    value.get("id").and_then(Value::as_str)
}

fn id_key_matches(key: &str) -> bool {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?:^id$|Id$|Ids$)").unwrap());
    re.is_match(key)
}

/// Replace volatile opaque ids while preserving equality relationships across
/// a parent and its child logs (`redactSessionSnapshotIds`).
pub fn redact_session_snapshot_ids(logs: &[String]) -> Vec<String> {
    let parsed: Vec<(Vec<Value>, bool)> = logs
        .iter()
        .map(|log| {
            let records = log
                .split('\n')
                .filter(|line| !line.trim().is_empty())
                .map(|line| parse_json(line.trim_end_matches('\r')))
                .collect::<Vec<_>>();
            (records, log.ends_with('\n'))
        })
        .collect();

    let mut token_by_value = OrderedStringMap::new();
    let mut next_by_kind: Vec<(String, u64)> = Vec::new();

    fn next_of(next_by_kind: &[(String, u64)], kind: &str) -> u64 {
        next_by_kind
            .iter()
            .find(|(k, _)| k == kind)
            .map(|(_, n)| *n)
            .unwrap_or(0)
    }

    let mut claim = |token_by_value: &mut OrderedStringMap,
                     next_by_kind: &mut Vec<(String, u64)>,
                     value: &Value,
                     kind: &str,
                     always: bool| {
        let Some(text) = value.as_str() else { return };
        if text.is_empty() || token_by_value.get(text).is_some() {
            return;
        }
        if !always && !redacted_candidate(text) {
            return;
        }
        if let Some(canonical) = canonical_token_regex().captures(text) {
            let canonical_kind = canonical[1].to_string();
            let ordinal: u64 = canonical[2].parse().expect("small ordinal");
            let current = next_of(next_by_kind, &canonical_kind);
            let updated = current.max(ordinal);
            upsert_kind(next_by_kind, &canonical_kind, updated);
            token_by_value.set(text.to_string(), text.to_string());
            return;
        }
        let next = next_of(next_by_kind, kind) + 1;
        upsert_kind(next_by_kind, kind, next);
        token_by_value.set(text.to_string(), format!("{{{{{kind}:{next}}}}}"));
    };

    fn upsert_kind(next_by_kind: &mut Vec<(String, u64)>, kind: &str, value: u64) {
        if let Some(entry) = next_by_kind.iter_mut().find(|(k, _)| k == kind) {
            entry.1 = value;
        } else {
            next_by_kind.push((kind.to_string(), value));
        }
    }

    for (records, _) in &parsed {
        if let Some(header) = records.first() {
            if header.get("type").and_then(Value::as_str) == Some("session") {
                if let Some(id) = header.get("id") {
                    claim(&mut token_by_value, &mut next_by_kind, id, "session", true);
                }
            }
        }
    }

    fn collect(
        value: &Value,
        record_type: Option<&str>,
        token_by_value: &mut OrderedStringMap,
        next_by_kind: &mut Vec<(String, u64)>,
        claim: &mut dyn FnMut(&mut OrderedStringMap, &mut Vec<(String, u64)>, &Value, &str, bool),
    ) {
        match value {
            Value::String(text) => {
                for caps in as_message_regex().captures_iter(text) {
                    claim(
                        token_by_value,
                        next_by_kind,
                        &Value::String(caps[1].to_string()),
                        "message",
                        false,
                    );
                }
                for caps in anonymous_user_regex().captures_iter(text) {
                    claim(
                        token_by_value,
                        next_by_kind,
                        &Value::String(caps[1].to_string()),
                        "id",
                        false,
                    );
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect(item, record_type, token_by_value, next_by_kind, claim);
                }
            }
            Value::Object(fields) => {
                if let Some(id) = message_id(value) {
                    claim(
                        token_by_value,
                        next_by_kind,
                        &Value::String(id.to_string()),
                        "message",
                        false,
                    );
                }
                for (child_key, item) in fields {
                    if record_type == Some("approval/asked")
                        || record_type == Some("approval/decided")
                    {
                        if child_key == "id" {
                            claim(token_by_value, next_by_kind, item, "approval", false);
                        }
                    } else if child_key == "commandId" {
                        claim(token_by_value, next_by_kind, item, "command", true);
                    } else if child_key == "rpcId" {
                        claim(token_by_value, next_by_kind, item, "rpc", true);
                    } else if child_key == "retryId" {
                        claim(token_by_value, next_by_kind, item, "retry", false);
                    } else if child_key == "runId" {
                        claim(token_by_value, next_by_kind, item, "workflow", false);
                    } else if id_key_matches(child_key) {
                        claim(token_by_value, next_by_kind, item, "id", false);
                    }
                    collect(item, record_type, token_by_value, next_by_kind, claim);
                }
            }
            _ => {}
        }
    }

    for (records, _) in &parsed {
        for record in records {
            if record.get("type").and_then(Value::as_str) == Some("feedback/message-put") {
                let version = record
                    .get("data")
                    .filter(|data| data.is_object())
                    .and_then(|data| data.get("item"))
                    .filter(|item| item.is_object())
                    .and_then(|item| item.get("version"))
                    .cloned();
                if let Some(version) = version {
                    claim(
                        &mut token_by_value,
                        &mut next_by_kind,
                        &version,
                        "id",
                        false,
                    );
                }
            }
            let record_type = record
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string);
            collect(
                record,
                record_type.as_deref(),
                &mut token_by_value,
                &mut next_by_kind,
                &mut claim,
            );
        }
    }

    let mut replacements: Vec<(String, String)> = token_by_value
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    replacements.sort_by_key(|(source, _)| std::cmp::Reverse(source.len()));

    fn replace(
        value: &Value,
        token_by_value: &OrderedStringMap,
        replacements: &[(String, String)],
    ) -> Value {
        match value {
            Value::String(text) => {
                if let Some(exact) = token_by_value.get(text) {
                    return Value::String(exact.to_string());
                }
                let mut out = text.clone();
                for (source, token) in replacements {
                    out = out.replace(source.as_str(), token);
                }
                Value::String(out)
            }
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| replace(item, token_by_value, replacements))
                    .collect(),
            ),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), replace(item, token_by_value, replacements)))
                    .collect(),
            ),
            scalar => scalar.clone(),
        }
    }

    parsed
        .iter()
        .map(|(records, trailing_newline)| {
            let content = records
                .iter()
                .map(|record| to_js_json(&replace(record, &token_by_value, &replacements)))
                .collect::<Vec<_>>()
                .join("\n");
            if *trailing_newline {
                format!("{content}\n")
            } else {
                content
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_names_select_highest_generation_contiguously() {
        let names = vec![
            "session.jsonl".to_string(),
            "session.1.jsonl".to_string(),
            "session.v2.jsonl".to_string(),
        ];
        let selected = session_fixture_names(&names);
        assert_eq!(selected, vec!["session.v2.jsonl", "session.1.jsonl"]);
    }

    #[test]
    fn fixture_name_roundtrips() {
        assert_eq!(session_fixture_name(0, 0), "session.jsonl");
        assert_eq!(session_fixture_name(2, 3), "session.2.v3.jsonl");
        let parsed = parse_session_fixture_name("session.2.v3.jsonl").unwrap();
        assert_eq!((parsed.index, parsed.version), (2, 3));
    }

    #[test]
    fn header_version_reads_generation() {
        let content = "{\"type\":\"session\",\"version\":4,\"id\":\"x\"}\n";
        assert_eq!(session_header_version(content, "test"), 4);
    }

    #[test]
    fn redaction_preserves_identity_relationships() {
        let uuid = "123e4567-e89b-42d3-a456-426614174000";
        let log = format!(
            "{{\"type\":\"session\",\"id\":\"{uuid}\",\"createdAt\":0}}\n{{\"type\":\"x\",\"data\":{{\"ref\":\"{uuid}\"}}}}\n"
        );
        let out = redact_session_snapshot_ids(&[log]);
        let redacted = &out[0];
        assert!(redacted.contains("{{session:1}}"), "{redacted}");
        assert!(!redacted.contains(uuid));
    }
}
