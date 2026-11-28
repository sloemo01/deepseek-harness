//! Relationship-preserving identity redaction for committed session snapshots.
//!
//! Ported from `packages/test-support/session-snapshot/src/identity.ts`.

use std::collections::HashMap;
use std::sync::OnceLock;

use dsh_prelude::serde_json::{self, Map, Value};
use regex::Regex;

fn uuid_fragment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap()
    })
}

fn short_job_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)-[0-9a-f]{16}$").unwrap())
}

fn canonical_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\{\{(session|message|approval|workflow|command|rpc|retry|id):([1-9]\d*)\}\}$")
            .unwrap()
    })
}

fn legacy_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\{\{(?:sessionId|messageId)\}\}$").unwrap())
}

fn as_message_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bas message ([0-9a-f-]{36})\b").unwrap())
}

fn anonymous_user_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bAnonymous user: ([0-9a-f-]{36})\b").unwrap())
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum IdentityKind {
    Session,
    Message,
    Approval,
    Workflow,
    Command,
    Rpc,
    Retry,
    Id,
}

impl IdentityKind {
    fn parse(value: &str) -> Self {
        match value {
            "session" => Self::Session,
            "message" => Self::Message,
            "approval" => Self::Approval,
            "workflow" => Self::Workflow,
            "command" => Self::Command,
            "rpc" => Self::Rpc,
            "retry" => Self::Retry,
            "id" => Self::Id,
            _ => unreachable!("canonical identity token kind"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Message => "message",
            Self::Approval => "approval",
            Self::Workflow => "workflow",
            Self::Command => "command",
            Self::Rpc => "rpc",
            Self::Retry => "retry",
            Self::Id => "id",
        }
    }
}

struct ParsedLog {
    records: Vec<Map<String, Value>>,
    trailing_newline: bool,
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn parse_lines_exact(log: &str) -> Vec<&str> {
    // Rust lacks JavaScript's regex split shorthand; reproduce /\r?\n/ explicitly.
    let bytes = log.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            let mut end = index;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            lines.push(&log[start..end]);
            index += 1;
            start = index;
        } else {
            index += 1;
        }
    }
    if start < log.len() {
        lines.push(&log[start..]);
    } else if log.is_empty() {
        lines.push("");
    }
    lines
}

fn parse_log_exact(log: &str) -> Result<ParsedLog, serde_json::Error> {
    let mut records = Vec::new();
    for line in parse_lines_exact(log) {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)?;
        if let Some(record) = value.as_object() {
            records.push(record.clone());
        } else {
            records.push(Map::new());
        }
    }
    Ok(ParsedLog {
        records,
        trailing_newline: log.ends_with('\n'),
    })
}

fn message_id(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    if object.get("id")?.as_str().is_some()
        && object.get("role")?.as_str().is_some()
        && object.get("content")?.as_array().is_some()
        && object.get("source")?.as_object().is_some()
    {
        object.get("id")?.as_str()
    } else {
        None
    }
}

fn redacted_candidate(value: &str) -> bool {
    uuid_fragment_re().is_match(value)
        || short_job_id_re().is_match(value)
        || legacy_token_re().is_match(value)
        || canonical_token_re().is_match(value)
}

fn id_key(key: &str) -> bool {
    key == "id" || key.ends_with("Id") || key.ends_with("Ids")
}

struct Redactor {
    token_by_value: HashMap<String, String>,
    next_by_kind: HashMap<IdentityKind, u64>,
}

impl Redactor {
    fn new() -> Self {
        Self {
            token_by_value: HashMap::new(),
            next_by_kind: HashMap::new(),
        }
    }

    fn claim(&mut self, value: &Value, kind: IdentityKind, always: bool) {
        let Some(value) = value.as_str() else { return };
        self.claim_str(value, kind, always)
    }

    fn claim_str(&mut self, value: &str, kind: IdentityKind, always: bool) {
        if value.is_empty() || self.token_by_value.contains_key(value) {
            return;
        }
        if !always && !redacted_candidate(value) {
            return;
        }
        if let Some(canonical) = canonical_token_re().captures(value) {
            let canonical_kind = IdentityKind::parse(canonical.get(1).unwrap().as_str());
            let ordinal = canonical.get(2).unwrap().as_str().parse::<u64>().unwrap();
            let next = self.next_by_kind.get(&canonical_kind).copied().unwrap_or(0);
            self.next_by_kind.insert(canonical_kind, next.max(ordinal));
            self.token_by_value
                .insert(value.to_string(), value.to_string());
            return;
        }
        let next = self.next_by_kind.get(&kind).copied().unwrap_or(0) + 1;
        self.next_by_kind.insert(kind, next);
        self.token_by_value
            .insert(value.to_string(), format!("{{{{{}:{next}}}}}", kind.name()));
    }

    fn collect(&mut self, value: &Value, record_type: Option<&str>) {
        if let Some(text) = value.as_str() {
            for capture in as_message_re().captures_iter(text) {
                self.claim_str(
                    capture.get(1).unwrap().as_str(),
                    IdentityKind::Message,
                    false,
                );
            }
            for capture in anonymous_user_re().captures_iter(text) {
                self.claim_str(capture.get(1).unwrap().as_str(), IdentityKind::Id, false);
            }
            return;
        }
        if let Some(items) = value.as_array() {
            for item in items {
                self.collect(item, record_type);
            }
            return;
        }
        let Some(object) = value.as_object() else {
            return;
        };

        if let Some(identified_message) = message_id(value) {
            self.claim_str(identified_message, IdentityKind::Message, false);
        }
        for (child_key, item) in object {
            if record_type == Some("approval/asked") || record_type == Some("approval/decided") {
                if child_key == "id" {
                    self.claim(item, IdentityKind::Approval, false);
                }
            } else if child_key == "commandId" {
                self.claim(item, IdentityKind::Command, true);
            } else if child_key == "rpcId" {
                self.claim(item, IdentityKind::Rpc, true);
            } else if child_key == "retryId" {
                self.claim(item, IdentityKind::Retry, false);
            } else if child_key == "runId" {
                self.claim(item, IdentityKind::Workflow, false);
            } else if id_key(child_key) {
                self.claim(item, IdentityKind::Id, false);
            }
            self.collect(item, record_type);
        }
    }

    fn replace(&self, value: &Value, replacements: &[(&String, &String)]) -> Value {
        if let Some(text) = value.as_str() {
            if let Some(exact) = self.token_by_value.get(text) {
                return Value::String(exact.clone());
            }
            let mut output = text.to_string();
            for (source, token) in replacements {
                output = output.replace(*source, token);
            }
            return Value::String(output);
        }
        if let Some(items) = value.as_array() {
            return Value::Array(
                items
                    .iter()
                    .map(|item| self.replace(item, replacements))
                    .collect(),
            );
        }
        if let Some(object) = value.as_object() {
            let mut out = Map::new();
            for (key, item) in object {
                out.insert(key.clone(), self.replace(item, replacements));
            }
            return Value::Object(out);
        }
        value.clone()
    }
}

/// Replace volatile opaque ids while preserving equality relationships across a parent and its child logs.
///
/// Returns compact JSONL with typed first-seen identity tokens. Invalid input JSON is returned as an error.
pub fn redact_session_snapshot_ids(logs: &[String]) -> Result<Vec<String>, serde_json::Error> {
    let parsed = logs
        .iter()
        .map(|log| parse_log_exact(log))
        .collect::<Result<Vec<_>, _>>()?;
    let mut redactor = Redactor::new();

    for log in &parsed {
        if let Some(header) = log.records.first() {
            if header.get("type").and_then(Value::as_str) == Some("session") {
                if let Some(id) = header.get("id") {
                    redactor.claim(id, IdentityKind::Session, true);
                }
            }
        }
    }

    for log in &parsed {
        for record in &log.records {
            if record.get("type").and_then(Value::as_str) == Some("feedback/message-put") {
                if let Some(data) = record.get("data").and_then(Value::as_object) {
                    if let Some(item) = data.get("item").and_then(Value::as_object) {
                        if let Some(version) = item.get("version") {
                            redactor.claim(version, IdentityKind::Id, false);
                        }
                    }
                }
            }
            redactor.collect(
                &Value::Object(record.clone()),
                record.get("type").and_then(Value::as_str),
            );
        }
    }

    let mut replacements = redactor.token_by_value.iter().collect::<Vec<_>>();
    replacements.sort_by(|(left, _), (right, _)| right.len().cmp(&left.len()));

    Ok(parsed
        .iter()
        .map(|log| {
            let content = log
                .records
                .iter()
                .map(|record| {
                    serde_json::to_string(
                        &redactor.replace(&Value::Object(record.clone()), &replacements),
                    )
                    .expect("serializing a JSON value cannot fail")
                })
                .collect::<Vec<_>>()
                .join("\n");
            if log.trailing_newline {
                format!("{content}\n")
            } else {
                content
            }
        })
        .collect())
}

/// Legacy infallible convenience for callers that already trust fixture JSONL.
pub fn redact_session_snapshot_ids_unchecked(logs: &[String]) -> Vec<String> {
    redact_session_snapshot_ids(logs)
        .expect("session snapshot JSONL must contain valid JSON records")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn lines(records: Vec<Value>) -> String {
        records
            .iter()
            .map(|record| serde_json::to_string(record).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn preserves_typed_relationships_and_fixed_points() {
        let parent = "11111111-1111-4111-8111-111111111111";
        let child = "22222222-2222-4222-8222-222222222222";
        let message = "33333333-3333-4333-8333-333333333333";
        let approval = "44444444-4444-4444-8444-444444444444";
        let run = "55555555-5555-4555-8555-555555555555";
        let parent_log = format!(
            "{}\n",
            lines(vec![
                json!({"type":"session","id":parent,"createdAt":1,"cwd":"/tmp/work"}),
                json!({"type":"approval/asked","data":{"id":approval}}),
                json!({"type":"tool-workflow/run-start","data":{"runId":run}}),
                json!({"type":"user/message","data":{"role":"user","content":[],"source":{"kind":"user"},"id":message}}),
            ])
        );
        let child_log = format!(
            "{}\n",
            lines(vec![
                json!({"type":"session","id":child,"parentSession":parent,"createdAt":2,"cwd":"/tmp/work"})
            ])
        );
        let redacted = redact_session_snapshot_ids(&[parent_log, child_log]).unwrap();
        assert!(redacted[0].contains("\"id\":\"{{session:1}}\""));
        assert!(redacted[1].contains("\"id\":\"{{session:2}}\""));
        assert!(redacted[1].contains("\"parentSession\":\"{{session:1}}\""));
        assert!(redacted[0].contains("\"id\":\"{{approval:1}}\""));
        assert!(redacted[0].contains("\"runId\":\"{{workflow:1}}\""));
        assert!(redacted[0].contains("\"id\":\"{{message:1}}\""));
        assert_eq!(redact_session_snapshot_ids(&redacted).unwrap(), redacted);
    }

    #[test]
    fn classifies_command_rpc_retry_and_semantic_text() {
        let semantic = "88888888-8888-4888-8888-888888888888";
        let anonymous = "99999999-9999-4999-8999-999999999999";
        let retry = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let source = lines(vec![json!({"type":"example","data":{
            "commandId":"command-7",
            "rpcId":"rpc-9",
            "retryId":retry,
            "requestId":"stable-readable-id",
            "text":format!("Retain this as message {semantic}. Anonymous user: {anonymous}"),
        }})]);
        let redacted = redact_session_snapshot_ids(&[source]).unwrap().remove(0);
        assert!(redacted.contains("\"commandId\":\"{{command:1}}\""));
        assert!(redacted.contains("\"rpcId\":\"{{rpc:1}}\""));
        assert!(redacted.contains("\"retryId\":\"{{retry:1}}\""));
        assert!(redacted.contains("as message {{message:1}}"));
        assert!(redacted.contains("Anonymous user: {{id:1}}"));
        assert!(redacted.contains("\"requestId\":\"stable-readable-id\""));
    }

    #[test]
    fn keeps_canonical_token_numbering() {
        let canonical = "{{message:7}}";
        let next = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let source = format!(
            "{}\n",
            lines(vec![
                json!({"type":"example","data":{"requestId":canonical}}),
                json!({"type":"user/message","data":{"role":"user","content":[],"source":{"kind":"user"},"id":canonical}}),
                json!({"type":"user/message","data":{"role":"user","content":[],"source":{"kind":"user"},"id":next}}),
            ])
        );
        let redacted = redact_session_snapshot_ids(&[source]).unwrap().remove(0);
        assert_eq!(redacted.matches("{{message:7}}").count(), 2);
        assert!(redacted.contains("\"id\":\"{{message:8}}\""));
        assert!(!redacted.contains("{{id:"));
    }
}
