//! Internal normalization support used by this unit's harness and suite port.
//!
//! The public normalizer surface is owned by migration unit `u043b`. These
//! functions deliberately stay crate-internal while providing the current-format
//! behavior `suite.rs` needs until cross-unit integration exposes that surface.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use dsh_prelude::anyhow::{Context as _, Result, anyhow};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Value};
use regex::Regex;

use crate::units::u043a::identity::redact_session_snapshot_ids;

const SESSION_ID: &str = "{{sessionId}}";
const MESSAGE_ID: &str = "{{messageId}}";
const USED_TOKENS: &str = "{{usedTokens}}";
const CWD: &str = "{{cwd}}";
const SYSTEM: &str = "{{system}}";
const TOOLS: &str = "{{tools}}";
const EVENT_TIME: &str = "{{eventTime}}";
const EVENT_OMITTED_BYTES: &str = "{{eventOmittedBytes}}";
const SOURCE_SESSION_FORMAT: &str = "{{sourceSessionFormatVersion}}";

fn packed_chunk_row_type(value: &str) -> bool {
    matches!(
        value,
        "text-chunks" | "reasoning-chunks" | "tool-call-chunks"
    )
}

fn cwd_rooted_path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\{\{cwd\}\}(?:[\\/][^\s<>\"'`]+)+"#).unwrap())
}

fn path_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(<path>)([^<]*)(</path>)").unwrap())
}

fn additional_instructions_path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(Additional instructions from: )([^\r\n]+)").unwrap())
}

fn uuid_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap()
    })
}

fn short_job_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)-[0-9a-f]{16}$").unwrap())
}

fn canonical_id_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{id:[1-9]\d*\}\}").unwrap())
}

fn embedded_event_time_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?m)^(  \"time\": )\d+(,\r?)$"#).unwrap())
}

fn event_read_omitted_bytes_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(\r?\n\r?\n\(Omitted )\d+( bytes\.)").unwrap())
}

fn file_uri_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:^|[^a-z0-9+.-])file:///?$").unwrap())
}

fn path_text_boundary(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'<' | b'>'
                | b'\''
                | b'"'
                | b'`'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b','
                | b';'
                | b':'
                | b'!'
                | b'?'
                | b'='
        )
}

/// Inputs the normalizers need to recognize a run's volatile values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct NormalizeContext {
    /// The session id(s) the run issued — replaced with `{{sessionId}}` in legacy mode.
    pub session_ids: Vec<String>,
    /// The generated cwd the run used — replaced with `{{cwd}}`.
    pub cwd: String,
    /// Other filesystem spellings of the same cwd.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cwd_aliases: Vec<String>,
}

/// How cwd-rooted path separators are represented after the cwd is tokenized.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub enum CwdPathMode {
    #[default]
    Canonical,
    Native,
}

/// Whether opaque UUID-like identities are tokenized or already-stable typed ids are preserved.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum IdentityMode {
    #[default]
    Legacy,
    Preserve,
}

/// Optional controls shared by stdout and session-log normalization.
#[derive(Clone, Debug, Default)]
pub struct NormalizeOptions {
    pub cwd_path_mode: CwdPathMode,
    pub identity_mode: IdentityMode,
}

/// Comparison controls for complete primary and child Session logs.
#[derive(Clone, Debug, Default)]
pub struct SessionSnapshotComparisonOptions {
    pub cwd_path_mode: CwdPathMode,
    pub native_writer_output: bool,
}

/// Return every known spelling of the generated cwd, most specific first.
fn cwd_spellings(ctx: &NormalizeContext) -> Vec<String> {
    let mut unique = Vec::<String>::new();
    for spelling in std::iter::once(&ctx.cwd).chain(ctx.cwd_aliases.iter()) {
        if !spelling.is_empty() && !unique.contains(spelling) {
            unique.push(spelling.clone());
        }
    }
    let mut mac_aliases = Vec::new();
    for spelling in &unique {
        if spelling.starts_with('/') && !spelling.starts_with("/private/") {
            mac_aliases.push(format!("/private{spelling}"));
        }
    }
    for alias in mac_aliases {
        if !unique.contains(&alias) {
            unique.push(alias);
        }
    }
    unique.sort_by_key(|value| std::cmp::Reverse(value.len()));
    unique
}

fn is_cwd_match(value: &str, start: usize, length: usize) -> bool {
    let bytes = value.as_bytes();
    let before = start
        .checked_sub(1)
        .and_then(|index| bytes.get(index))
        .copied();
    let after = bytes.get(start + length).copied();
    let after_punctuation = bytes.get(start + length + 1).copied();
    let starts_at_boundary = before.is_none()
        || before.is_some_and(path_text_boundary)
        || file_uri_prefix_re().is_match(&value[..start]);
    let ends_at_boundary = after.is_none()
        || after == Some(b'/')
        || after == Some(b'\\')
        || after.is_some_and(path_text_boundary)
        || (after == Some(b'.') && after_punctuation.is_none_or(path_text_boundary));
    starts_at_boundary && ends_at_boundary
}

fn replace_cwd_spelling(value: &str, spelling: &str, replacement: &str) -> String {
    if spelling.is_empty() {
        return value.to_string();
    }
    let mut cursor = 0usize;
    let mut out = String::new();
    while cursor < value.len() {
        let Some(relative) = value[cursor..].find(spelling) else {
            out.push_str(&value[cursor..]);
            return out;
        };
        let start = cursor + relative;
        let end = start + spelling.len();
        if is_cwd_match(value, start, spelling.len()) {
            out.push_str(&value[cursor..start]);
            out.push_str(replacement);
        } else {
            out.push_str(&value[cursor..end]);
        }
        cursor = end;
    }
    out
}

fn replace_cwd(value: &str, ctx: &NormalizeContext, replacement: &str) -> String {
    let mut out = value.to_string();
    for spelling in cwd_spellings(ctx) {
        out = replace_cwd_spelling(&out, &spelling, replacement);
    }
    out
}

fn canonicalize_embedded_paths(value: &str) -> String {
    let with_tags = path_tag_re()
        .replace_all(value, |captures: &regex::Captures<'_>| {
            format!(
                "{}{}{}",
                &captures[1],
                captures[2].replace('\\', "/"),
                &captures[3],
            )
        })
        .into_owned();
    additional_instructions_path_re()
        .replace_all(&with_tags, |captures: &regex::Captures<'_>| {
            format!("{}{}", &captures[1], captures[2].replace('\\', "/"))
        })
        .into_owned()
}

fn is_spill_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-')
}

fn scan_snapshot_spill_paths(content: &str) -> Vec<(usize, usize, String)> {
    // Rewriting the JavaScript lookahead spill regex as a scanner keeps the
    // terminator outside the replaced path exactly as the source regexp did.
    let bytes = content.as_bytes();
    let mut matches = Vec::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let mut start = None;
        for marker in [
            "/tmp/dsh-acp-snap-",
            "\\tmp\\dsh-acp-snap-",
            "/t/dsh-acp-snap-",
            "\\t\\dsh-acp-snap-",
            "/tmp/dsh-acp-snapshot-spill",
            "\\tmp\\dsh-acp-snapshot-spill",
        ] {
            if content[cursor..].starts_with(marker) {
                start = Some(cursor);
                break;
            }
        }
        let Some(path_start) = start else {
            cursor += 1;
            continue;
        };
        let mut end = bytes.len();
        for index in path_start..bytes.len() {
            let byte = bytes[index];
            if byte.is_ascii_whitespace() || matches!(byte, b')' | b'"') {
                end = index;
                break;
            }
        }
        let candidate = &content[path_start..end];
        if let Some(file_start) = candidate.rfind(['/', '\\']) {
            let stem_and_name = &candidate[file_start + 1..];
            if let Some(dash) = stem_and_name.find('-') {
                let name = &stem_and_name[dash + 1..];
                if !name.is_empty() && name.bytes().all(is_spill_name_char) {
                    matches.push((path_start, end, name.to_string()));
                    cursor = end;
                    continue;
                }
            }
        }
        cursor += 1;
    }
    matches
}

fn replace_spill_paths(value: &str) -> String {
    let snapshot_matches = scan_snapshot_spill_paths(value);
    if snapshot_matches.is_empty() {
        return replace_local_spill_paths(value);
    }
    let mut out = String::new();
    let mut cursor = 0usize;
    for (start, end, name) in snapshot_matches {
        out.push_str(&value[cursor..start]);
        out.push_str(&format!("{{{{spillLocator:{name}}}}}"));
        cursor = end;
    }
    out.push_str(&value[cursor..]);
    replace_local_spill_paths(&out)
}

fn replace_local_spill_paths(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut replacements = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = value[cursor..].find("{{cwd}}") {
        let start = cursor + relative;
        let after = start + "{{cwd}}".len();
        if bytes.get(after).is_none_or(|b| *b != b'/' && *b != b'\\') {
            cursor = after;
            continue;
        }
        let mut end = after;
        while end < bytes.len()
            && !bytes[end].is_ascii_whitespace()
            && !matches!(bytes[end], b')' | b'"' | b'<')
        {
            end += 1;
        }
        let candidate = &value[start..end];
        if let Some(file_start) = candidate.rfind(['/', '\\']) {
            let stem_and_name = &candidate[file_start + 1..];
            if candidate.contains(".spill") {
                if let Some(dash) = stem_and_name.find('-') {
                    let name = &stem_and_name[dash + 1..];
                    if !name.is_empty() && name.bytes().all(is_spill_name_char) {
                        replacements.push((start, end, name.to_string()));
                    }
                }
            }
        }
        cursor = end.max(after + 1);
    }
    let mut out = String::new();
    let mut last = 0usize;
    for (start, end, name) in replacements {
        out.push_str(&value[last..start]);
        out.push_str(&format!("{{{{spillLocator:{name}}}}}"));
        last = end;
    }
    out.push_str(&value[last..]);
    out
}

fn scrub_embedded_event_read(value: &str) -> String {
    // The JavaScript implementation isolates a `Target event seq` fenced JSON
    // region with a lookahead. Apply the same two substitutions only inside
    // that distinctive envelope; all neighboring model/tool text is untouched.
    let mut out = value.to_string();
    if !out.contains("Target event seq ") || !out.contains("```json") {
        return out;
    }
    out = embedded_event_time_re()
        .replace_all(&out, format!("$1{EVENT_TIME}$2").as_str())
        .into_owned();
    event_read_omitted_bytes_re()
        .replace_all(&out, format!("$1{EVENT_OMITTED_BYTES}$2").as_str())
        .into_owned()
}

fn scrub_string(
    value: &str,
    ctx: &NormalizeContext,
    cwd_path_mode: CwdPathMode,
    identity_mode: IdentityMode,
) -> String {
    let mut out = replace_cwd(value, ctx, CWD);
    out = out.replace(&format!("/private{CWD}"), CWD);
    if cwd_path_mode == CwdPathMode::Canonical {
        out = cwd_rooted_path_re()
            .replace_all(&out, |captures: &regex::Captures<'_>| {
                captures[0].replace('\\', "/")
            })
            .into_owned();
        out = canonicalize_embedded_paths(&out);
    }
    out = replace_spill_paths(&out);
    out = scrub_embedded_event_read(&out);
    if identity_mode == IdentityMode::Legacy {
        for id in &ctx.session_ids {
            out = out.replace(id, SESSION_ID);
        }
        out = uuid_re().replace_all(&out, SESSION_ID).into_owned();
    }
    out
}

fn scrub_value(
    value: &Value,
    ctx: &NormalizeContext,
    cwd_path_mode: CwdPathMode,
    identity_mode: IdentityMode,
    key: Option<&str>,
) -> Value {
    if let Some(text) = value.as_str() {
        if identity_mode == IdentityMode::Legacy && key == Some("messageId") {
            return Value::String(MESSAGE_ID.to_string());
        }
        let scrubbed = scrub_string(text, ctx, cwd_path_mode, identity_mode);
        return Value::String(
            if cwd_path_mode == CwdPathMode::Canonical && key == Some("path") {
                scrubbed.replace('\\', "/")
            } else {
                scrubbed
            },
        );
    }
    if let Some(items) = value.as_array() {
        return Value::Array(
            items
                .iter()
                .map(|item| scrub_value(item, ctx, cwd_path_mode, identity_mode, None))
                .collect(),
        );
    }
    if let Some(object) = value.as_object() {
        let mut out = Map::new();
        for (child_key, child) in object {
            out.insert(
                child_key.clone(),
                scrub_value(child, ctx, cwd_path_mode, identity_mode, Some(child_key)),
            );
        }
        if object.get("sessionUpdate").and_then(Value::as_str) == Some("usage_update")
            && object.get("used").and_then(Value::as_f64).is_some()
        {
            out.insert("used".to_string(), Value::String(USED_TOKENS.to_string()));
        }
        return Value::Object(out);
    }
    value.clone()
}

fn decode_seq_ranges(value: &Value) -> Result<Vec<u64>> {
    let Some(entries) = value.as_array() else {
        return Err(anyhow!("sourceEventSeqs must be an array"));
    };
    let mut decoded = Vec::new();
    let mut has_range = false;
    for entry in entries {
        if let Some(seq) = entry.as_u64() {
            if seq <= (1u64 << 53) {
                decoded.push(seq);
                continue;
            }
            return Err(anyhow!(
                "sourceEventSeqs must contain non-negative safe integers"
            ));
        }
        let Some(pair) = entry.as_array().filter(|pair| pair.len() == 2) else {
            return Err(anyhow!(
                "sourceEventSeqs range entries must be [start, end] pairs"
            ));
        };
        let start = pair[0]
            .as_u64()
            .filter(|value| *value <= (1u64 << 53))
            .ok_or_else(|| anyhow!("sourceEventSeqs must contain non-negative safe integers"))?;
        let end = pair[1]
            .as_u64()
            .filter(|value| *value <= (1u64 << 53))
            .ok_or_else(|| anyhow!("sourceEventSeqs must contain non-negative safe integers"))?;
        if end < start {
            return Err(anyhow!("sourceEventSeqs ranges require start <= end"));
        }
        for seq in start..=end {
            decoded.push(seq);
        }
        has_range = true;
    }
    if has_range && !decoded.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(anyhow!(
            "sourceEventSeqs ranges must be strictly increasing"
        ));
    }
    Ok(decoded)
}

fn expand_source_event_seqs(record: &mut Map<String, Value>) -> Result<()> {
    if let Some(value) = record.get("sourceEventSeqs").cloned() {
        let decoded = decode_seq_ranges(&value)?;
        record.insert(
            "sourceEventSeqs".to_string(),
            Value::Array(
                decoded
                    .into_iter()
                    .map(|seq| Value::Number(seq.into()))
                    .collect(),
            ),
        );
    }
    Ok(())
}

fn set_numeric_field(object: &mut Map<String, Value>, key: &str) {
    if object.get(key).and_then(Value::as_f64).is_some() {
        object.insert(key.to_string(), Value::Number(0.into()));
    }
}

fn object_mut<'a>(value: &'a mut Value) -> Option<&'a mut Map<String, Value>> {
    value.as_object_mut()
}

fn normalize_feedback_clocks(record: &mut Map<String, Value>) {
    if record.get("type").and_then(Value::as_str) != Some("feedback/message-put") {
        return;
    }
    let Some(data) = record.get_mut("data").and_then(object_mut) else {
        return;
    };
    let Some(item) = data.get_mut("item").and_then(object_mut) else {
        return;
    };
    set_numeric_field(item, "createdAt");
    set_numeric_field(item, "updatedAt");
}

fn zero_object_keys(value: Option<&mut Value>, keys: &[&str]) {
    let Some(object) = value.and_then(object_mut) else {
        return;
    };
    for key in keys {
        set_numeric_field(object, key);
    }
}

fn normalize_timeline_clocks(record: &mut Map<String, Value>) {
    let record_type = record
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(data) = record.get_mut("data").and_then(object_mut) else {
        return;
    };
    match record_type.as_deref() {
        Some("plugin:timeline/tree") => {
            let receipt_present = data.get("receipt").cloned();
            if let Some(mut receipt) = receipt_present {
                zero_object_keys(Some(&mut receipt), &["at", "previousAt"]);
                data.insert("receipt".to_string(), receipt);
            }
            let tree_copy = data.get("tree").cloned();
            if let Some(mut tree) = tree_copy {
                if let Some(tree_object) = tree.as_object_mut() {
                    set_numeric_field(tree_object, "createdAt");
                    set_numeric_field(tree_object, "lastTaskUpdate");
                    if let Some(tasks) = tree_object.get_mut("tasks").and_then(Value::as_array_mut)
                    {
                        for task in tasks {
                            zero_object_keys(Some(task), &["createdAt", "updatedAt"]);
                        }
                    }
                }
                data.insert("tree".to_string(), tree);
            }
        }
        Some("tool/result") => {
            let meta_copy = data.get("meta").cloned();
            if let Some(mut meta) = meta_copy {
                if let Some(meta_object) = meta.as_object_mut() {
                    if let Some(timeline) = meta_object.get_mut("timeline") {
                        zero_object_keys(Some(timeline), &["at", "previousAt"]);
                    }
                }
                data.insert("meta".to_string(), meta);
            }
        }
        _ => {}
    }
}

fn parse_jsonl_objects(text: &str) -> Result<Vec<Map<String, Value>>> {
    text.split('\n')
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let value: Value = serde_json::from_str(line)
                .with_context(|| format!("invalid JSONL record: {line}"))?;
            value
                .as_object()
                .cloned()
                .ok_or_else(|| anyhow!("JSONL record must be an object"))
        })
        .collect()
}

fn stringify_jsonl(records: &[Map<String, Value>]) -> String {
    records
        .iter()
        .map(|record| serde_json::to_string(record).expect("JSON object serialization cannot fail"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Normalize a raw stdout transcript into deterministic newline-delimited JSON-RPC frames.
pub fn normalize_stdout(
    raw_stdout: &str,
    ctx: &NormalizeContext,
    options: &NormalizeOptions,
) -> Result<String> {
    let lines = raw_stdout
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();
    let mut id_seq = HashMap::<String, u64>::new();
    let mut frames = Vec::with_capacity(lines.len());
    for line in lines {
        let frame: Value = serde_json::from_str(line)?;
        let Value::Object(mut object) = frame else {
            return Err(anyhow!("stdout frame must be a JSON object"));
        };
        if let Some(id) = object.get("id").cloned().filter(|id| !id.is_null()) {
            let key = serde_json::to_string(&id)?;
            let next = id_seq.len() as u64 + 1;
            let stable = *id_seq.entry(key).or_insert(next);
            object.insert("id".to_string(), Value::Number(stable.into()));
        }
        frames.push(scrub_value(
            &Value::Object(object),
            ctx,
            options.cwd_path_mode,
            options.identity_mode,
            None,
        ));
    }
    Ok(frames
        .iter()
        .map(|frame| serde_json::to_string(frame).expect("JSON object serialization cannot fail"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n")
}

/// Normalize a session JSONL log into a stable expected output.
pub fn normalize_session_log(
    raw_log: &str,
    ctx: &NormalizeContext,
    options: &NormalizeOptions,
) -> Result<String> {
    let parsed = parse_jsonl_objects(raw_log)?;
    let mut job_tokens = HashMap::<String, String>::new();
    let reserved_tokens = canonical_id_token_re()
        .find_iter(raw_log)
        .map(|found| found.as_str().to_string())
        .collect::<HashSet<_>>();
    let mut next_job_token = 1u64;
    if options.identity_mode == IdentityMode::Legacy {
        for record in &parsed {
            let record_type = record.get("type").and_then(Value::as_str);
            if record_type != Some("job/registered") && record_type != Some("job/settled") {
                continue;
            }
            let Some(id) = record
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("jobId"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if (!uuid_re().is_match(id) && !short_job_id_re().is_match(id))
                || job_tokens.contains_key(id)
            {
                continue;
            }
            let mut token;
            loop {
                token = format!("{{{{id:{next_job_token}}}}}");
                next_job_token += 1;
                if !reserved_tokens.contains(&token) {
                    break;
                }
            }
            job_tokens.insert(id.to_string(), token);
        }
    }
    let replace_jobs = |value: &Value| -> Value {
        fn inner(value: &Value, tokens: &HashMap<String, String>) -> Value {
            if let Some(text) = value.as_str() {
                let mut output = text.to_string();
                for (id, token) in tokens {
                    output = output.replace(id, token);
                }
                return Value::String(output);
            }
            if let Some(items) = value.as_array() {
                return Value::Array(items.iter().map(|item| inner(item, tokens)).collect());
            }
            if let Some(object) = value.as_object() {
                return Value::Object(
                    object
                        .iter()
                        .map(|(key, item)| (key.clone(), inner(item, tokens)))
                        .collect(),
                );
            }
            value.clone()
        }
        inner(value, &job_tokens)
    };

    let mut records = Vec::with_capacity(parsed.len());
    for raw in parsed {
        let replaced = if job_tokens.is_empty() {
            Value::Object(raw)
        } else {
            replace_jobs(&Value::Object(raw))
        };
        let mut record = replaced
            .as_object()
            .cloned()
            .ok_or_else(|| anyhow!("JSONL record must be an object"))?;
        let record_type = record
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string);
        if record_type.as_deref() == Some("session") {
            if record.contains_key("createdAt") {
                record.insert("createdAt".to_string(), Value::Number(0.into()));
            }
        } else if record_type.as_deref().is_some_and(packed_chunk_row_type) {
            if record.contains_key("seq") {
                record.insert("seq".to_string(), Value::Number(0.into()));
            }
            if record.contains_key("time") {
                record.insert("time".to_string(), Value::Number(0.into()));
            }
            if record.contains_key("seq0") {
                record.insert("seq0".to_string(), Value::Number(0.into()));
            }
            if record.contains_key("time0") {
                record.insert("time0".to_string(), Value::Number(0.into()));
            }
            if let Some(dt) = record
                .get_mut("data")
                .and_then(object_mut)
                .and_then(|data| data.get_mut("dt"))
                .and_then(Value::as_array_mut)
            {
                for gap in dt {
                    *gap = Value::Number(0.into());
                }
            }
        } else if record.contains_key("time") {
            record.insert("time".to_string(), Value::Number(0.into()));
        }

        if matches!(
            record_type.as_deref(),
            Some("assistant/message") | Some("assistant/attempt")
        ) {
            if let Some(stream) = record
                .get_mut("data")
                .and_then(object_mut)
                .and_then(|data| data.get_mut("stream"))
                .and_then(Value::as_array_mut)
            {
                for member in stream {
                    if let Some(member) = member.as_object_mut() {
                        set_numeric_field(member, "time");
                        set_numeric_field(member, "time0");
                        if let Some(dt) = member.get_mut("dt").and_then(Value::as_array_mut) {
                            for gap in dt {
                                *gap = Value::Number(0.into());
                            }
                        }
                    }
                }
            }
        }
        if record_type.as_deref() == Some("hook/result") {
            if let Some(data) = record.get_mut("data").and_then(object_mut) {
                if data.contains_key("durationMs") {
                    data.insert("durationMs".to_string(), Value::Number(0.into()));
                }
            }
        }
        normalize_feedback_clocks(&mut record);
        normalize_timeline_clocks(&mut record);
        if matches!(
            record_type.as_deref(),
            Some("job/registered") | Some("job/settled")
        ) {
            if let Some(data) = record.get_mut("data").and_then(object_mut) {
                if data.contains_key("startedAt") {
                    data.insert("startedAt".to_string(), Value::Number(0.into()));
                }
                if data.contains_key("finishedAt") {
                    data.insert("finishedAt".to_string(), Value::Number(0.into()));
                }
            }
        }
        if record_type.as_deref() == Some("goal/change") {
            if let Some(data) = record.get_mut("data").and_then(object_mut) {
                if data.contains_key("createdAt") {
                    data.insert("createdAt".to_string(), Value::Number(0.into()));
                }
                if data.contains_key("updatedAt") {
                    data.insert("updatedAt".to_string(), Value::Number(0.into()));
                }
            }
        }
        if record_type.as_deref() == Some("subagent/catalog") {
            if let Some(data) = record.get_mut("data").and_then(object_mut) {
                if data.contains_key("childCreatedAt") {
                    data.insert("childCreatedAt".to_string(), Value::Number(0.into()));
                }
            }
        }
        expand_source_event_seqs(&mut record)?;
        records.push(
            scrub_value(
                &Value::Object(record),
                ctx,
                options.cwd_path_mode,
                options.identity_mode,
                None,
            )
            .as_object()
            .cloned()
            .expect("scrubbing an object preserves an object"),
        );
    }
    Ok(stringify_jsonl(&records))
}

fn omit_fixture_envelope(record: &mut Map<String, Value>) {
    record.remove("seq");
    record.remove("time");
    record.remove("seq0");
    record.remove("time0");
}

fn project_session_snapshot(raw_log: &str) -> Result<String> {
    let mut lines = raw_log
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err(anyhow!("session snapshot must start with a session header"));
    }
    let header = lines.remove(0).to_string();
    let mut body = Vec::new();
    for line in lines {
        let value: Value = serde_json::from_str(line)?;
        let mut record = value
            .as_object()
            .cloned()
            .ok_or_else(|| anyhow!("JSONL record must be an object"))?;
        omit_fixture_envelope(&mut record);
        body.push(serde_json::to_string(&record).expect("JSON object serialization cannot fail"));
    }
    Ok(format!(
        "{header}{}\n",
        if body.is_empty() {
            String::new()
        } else {
            format!("\n{}", body.join("\n"))
        }
    ))
}

fn scrub_system_prompt(data: &mut Map<String, Value>) -> bool {
    let Some(message) = data.get_mut("message").and_then(object_mut) else {
        return false;
    };
    let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for block in blocks {
        let Some(block) = block.as_object_mut() else {
            continue;
        };
        let Some(text_value) = block.get_mut("text") else {
            continue;
        };
        let Some(text) = text_value.as_str() else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let trimmed = text.trim();
        let start = text.find(trimmed).unwrap_or(0);
        let replacement = format!(
            "{}{SYSTEM}{}",
            &text[..start],
            &text[start + trimmed.len()..]
        );
        *text_value = Value::String(replacement);
        changed = true;
    }
    changed
}

fn scrub_model_request_content(raw_log: &str, system: bool, tools: bool) -> Result<String> {
    let lines = raw_log.split('\n').collect::<Vec<_>>();
    let mut records = Vec::with_capacity(lines.len());
    for line in &lines {
        if line.trim().is_empty() {
            records.push(None);
        } else {
            let value: Value = serde_json::from_str(line)?;
            records.push(Some(
                value
                    .as_object()
                    .cloned()
                    .ok_or_else(|| anyhow!("JSONL record must be an object"))?,
            ));
        }
    }
    let retain_tool_names = records
        .iter()
        .flatten()
        .any(|record| record.get("type").and_then(Value::as_str) == Some("developer/message"));
    let mut out = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let Some(mut record) = records[index].clone() else {
            out.push((*line).to_string());
            continue;
        };
        let mut replacement = None;
        let record_type = record
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(data) = record.get_mut("data").and_then(object_mut) {
            if system
                && record_type.as_deref() == Some("system/message")
                && scrub_system_prompt(data)
            {
                replacement = Some(
                    serde_json::to_string(&record).expect("JSON object serialization cannot fail"),
                );
            } else if tools && record_type.as_deref() == Some("request/header") {
                if let Some(header) = data.get_mut("header").and_then(object_mut) {
                    if header.contains_key("tools") {
                        let replacement_tools = if retain_tool_names {
                            match header.get("tools").and_then(Value::as_array) {
                                Some(items) => Value::Array(
                                    items
                                        .iter()
                                        .map(|tool| {
                                            if tool.is_string() {
                                                tool.clone()
                                            } else {
                                                tool.get("name").cloned().unwrap_or(Value::Null)
                                            }
                                        })
                                        .collect(),
                                ),
                                None => Value::String(TOOLS.to_string()),
                            }
                        } else {
                            Value::String(TOOLS.to_string())
                        };
                        header.insert("tools".to_string(), replacement_tools);
                        replacement = Some(
                            serde_json::to_string(&record)
                                .expect("JSON object serialization cannot fail"),
                        );
                    }
                }
            }
        }
        out.push(replacement.unwrap_or_else(|| (*line).to_string()));
    }
    Ok(out.join("\n"))
}

/// Replace system text with `{{system}}`, preserving surrounding whitespace and separators.
pub fn scrub_system_prompts(raw_log: &str) -> Result<String> {
    scrub_model_request_content(raw_log, true, false)
}

/// Replace request-header tool schemas with `{{tools}}` while retaining field presence.
pub fn scrub_tool_schemas(raw_log: &str) -> Result<String> {
    scrub_model_request_content(raw_log, false, true)
}

/// Replace all bulky model-request content in a session JSONL with stable tokens.
pub fn scrub_model_request_bulk(raw_log: &str) -> Result<String> {
    scrub_model_request_content(raw_log, true, true)
}

/// Project a persisted session log while tokenizing prompt text and schema bulk.
pub fn scrub_session_snapshot(raw_log: &str) -> Result<String> {
    let scrubbed = scrub_model_request_bulk(raw_log)?;
    let mut output = Vec::new();
    let mut record_index = 0usize;
    for line in scrubbed.split('\n') {
        if line.trim().is_empty() {
            output.push(line.to_string());
            continue;
        }
        let is_header = record_index == 0;
        record_index += 1;
        if is_header {
            let value: Value = serde_json::from_str(line)?;
            if value.get("type").and_then(Value::as_str) != Some("session") {
                return Err(anyhow!("session snapshot must start with a session header"));
            }
            output.push(line.to_string());
            continue;
        }
        let value: Value = serde_json::from_str(line)?;
        let mut record = value
            .as_object()
            .cloned()
            .ok_or_else(|| anyhow!("JSONL record must be an object"))?;
        omit_fixture_envelope(&mut record);
        expand_source_event_seqs(&mut record)?;
        normalize_feedback_clocks(&mut record);
        normalize_timeline_clocks(&mut record);
        output.push(serde_json::to_string(&record).expect("JSON object serialization cannot fail"));
    }
    Ok(output.join("\n"))
}

/// Normalize and project persisted session JSONL for a committed fixture.
pub fn normalize_session_snapshot(
    raw_log: &str,
    ctx: &NormalizeContext,
    options: &NormalizeOptions,
) -> Result<String> {
    project_session_snapshot(&scrub_session_snapshot(&normalize_session_log(
        raw_log, ctx, options,
    )?)?)
}

/// Read the declared physical generation from one Session JSONL header.
pub(crate) fn session_header_version(content: &str, label: &str) -> Result<u64> {
    let line = content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| anyhow!("{label}: session fixture is empty"))?;
    let value: Value = serde_json::from_str(line)
        .with_context(|| format!("{label}: session header contains invalid JSON"))?;
    if value.get("type").and_then(Value::as_str) != Some("session") {
        return Err(anyhow!("{label}: first record must be a Session header"));
    }
    value
        .get("version")
        .and_then(Value::as_u64)
        .filter(|version| *version <= (1u64 << 53))
        .ok_or_else(|| {
            anyhow!("{label}: Session header version must be a non-negative safe integer")
        })
}

/// Omit artifact header generation metadata for comparison.
pub fn normalize_session_format_metadata(
    raw_log: &str,
    source_version: Option<u64>,
) -> Result<String> {
    let mut out = Vec::new();
    for line in raw_log.split('\n') {
        if line.trim().is_empty() {
            out.push(line.to_string());
            continue;
        }
        let value: Value = serde_json::from_str(line)?;
        let Some(mut record) = value.as_object().cloned() else {
            out.push(line.to_string());
            continue;
        };
        if record.get("type").and_then(Value::as_str) == Some("session")
            && record.contains_key("version")
        {
            record.remove("version");
            out.push(serde_json::to_string(&record)?);
        } else if source_version.is_some()
            && record.get("type").and_then(Value::as_str)
                == Some("session-log-deepseek/delivery-accepted")
        {
            let matches_source = record
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("sessionFormatVersion"))
                .and_then(Value::as_u64)
                == source_version;
            if !matches_source {
                out.push(line.to_string());
                continue;
            }
            if let Some(data) = record.get_mut("data").and_then(object_mut) {
                data.insert(
                    "sessionFormatVersion".to_string(),
                    Value::String(SOURCE_SESSION_FORMAT.to_string()),
                );
            }
            out.push(serde_json::to_string(&record)?);
        } else {
            out.push(line.to_string());
        }
    }
    Ok(out.join("\n"))
}

fn has_session_format_version(raw_log: &str) -> Result<bool> {
    let first = raw_log
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| anyhow!("session snapshot must start with a session header"))?;
    let value: Value = serde_json::from_str(first)?;
    if value.get("type").and_then(Value::as_str) != Some("session") {
        return Err(anyhow!("session snapshot must start with a session header"));
    }
    Ok(value
        .as_object()
        .is_some_and(|object| object.contains_key("version")))
}

/// Cross-unit integration seam for released fixture migration.
///
/// The TypeScript implementation delegates historical-generation restoration to
/// `dsh-llm-replay`. Native current-format output is already comparable, so the
/// local implementation is the identity; historical migration is reported as a
/// cross-unit integration hook rather than duplicated in this lane.
pub(crate) fn prepare_session_snapshot_fixture_for_comparison(text: &str) -> Result<String> {
    Ok(text.to_string())
}

/// Normalize one scenario's primary and child logs with shared typed identity redaction.
pub fn normalize_session_snapshots(
    raw_logs: &[String],
    ctx: &NormalizeContext,
    options: &SessionSnapshotComparisonOptions,
) -> Result<Vec<String>> {
    let mut comparable = Vec::with_capacity(raw_logs.len());
    for log in raw_logs {
        if !has_session_format_version(log)? {
            comparable.push(normalize_session_format_metadata(log, None)?);
        } else {
            let current = prepare_session_snapshot_fixture_for_comparison(log)?;
            let source_version = options
                .native_writer_output
                .then(|| session_header_version(log, "source Session snapshot"))
                .transpose()?;
            comparable.push(normalize_session_format_metadata(&current, source_version)?);
        }
    }
    let redacted = redact_session_snapshot_ids(&comparable)?;
    redacted
        .iter()
        .map(|log| {
            let mut nested_ctx = ctx.clone();
            nested_ctx.session_ids.clear();
            let normalized = normalize_session_log(
                log,
                &nested_ctx,
                &NormalizeOptions {
                    cwd_path_mode: options.cwd_path_mode,
                    identity_mode: IdentityMode::Preserve,
                },
            )?;
            project_session_snapshot(&scrub_session_snapshot(&normalized)?)
        })
        .collect()
}

/// Store one generated workspace as `{{cwd}}` while retaining every other session value.
pub fn tokenize_session_fixture_cwd(raw_log: &str, workspace_cwd: Option<&str>) -> Result<String> {
    let lines = raw_log.split('\n').collect::<Vec<_>>();
    let first_line = lines.iter().find(|line| !line.trim().is_empty());
    let mut cwd = workspace_cwd.unwrap_or("").to_string();
    if workspace_cwd.is_none() {
        if let Some(first_line) = first_line {
            let value: Value = serde_json::from_str(first_line)?;
            cwd = value
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
    }
    let basename = cwd.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    if basename.is_empty() {
        return Err(anyhow!(
            "acp-snapshot: cannot tokenize a cwd without a basename"
        ));
    }
    let ctx = NormalizeContext {
        session_ids: Vec::new(),
        cwd,
        cwd_aliases: Vec::new(),
    };
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if line.trim().is_empty() {
            out.push(line.to_string());
            continue;
        }
        let value: Value = serde_json::from_str(line)?;
        out.push(serde_json::to_string(&tokenize_fixture_value(
            &value, &ctx, &basename,
        ))?);
    }
    Ok(out.join("\n"))
}

fn tokenize_fixture_string(value: &str, ctx: &NormalizeContext, basename: &str) -> String {
    let exact = replace_cwd(value, ctx, CWD);
    // Replace any absolute path whose final segment is the generated cwd basename.
    // This scanner mirrors the source regular expression without depending on
    // lookahead support.
    let mut out = exact.clone();
    if !basename.is_empty() {
        let mut search = 0usize;
        let mut rewritten = String::new();
        let mut last = 0usize;
        while let Some(relative) = exact[search..].find(basename) {
            let end = search + relative + basename.len();
            let mut start = search + relative;
            while start > 0 {
                let byte = exact.as_bytes()[start - 1];
                if byte == b'/' || byte == b'\\' {
                    let mut root = start - 1;
                    while root > 0 && !path_text_boundary(exact.as_bytes()[root - 1]) {
                        root -= 1;
                    }
                    start = root;
                    break;
                }
                if path_text_boundary(byte) {
                    break;
                }
                start -= 1;
            }
            let boundary_after = exact
                .as_bytes()
                .get(end)
                .is_none_or(|byte| *byte == b'/' || *byte == b'\\' || path_text_boundary(*byte));
            if boundary_after && start < search + relative {
                rewritten.push_str(&exact[last..start]);
                rewritten.push_str(CWD);
                last = end;
            }
            search = end;
        }
        rewritten.push_str(&exact[last..]);
        out = rewritten;
    }
    out.replace(&format!("/private{CWD}"), CWD)
}

fn tokenize_fixture_value(value: &Value, ctx: &NormalizeContext, basename: &str) -> Value {
    if let Some(text) = value.as_str() {
        return Value::String(tokenize_fixture_string(text, ctx, basename));
    }
    if let Some(items) = value.as_array() {
        return Value::Array(
            items
                .iter()
                .map(|item| tokenize_fixture_value(item, ctx, basename))
                .collect(),
        );
    }
    if let Some(object) = value.as_object() {
        return Value::Object(
            object
                .iter()
                .map(|(key, item)| (key.clone(), tokenize_fixture_value(item, ctx, basename)))
                .collect(),
        );
    }
    value.clone()
}

/// Extract every snapshot-mode spill path from a session log, keyed by spill filename.
pub fn extract_snapshot_spill_paths(content: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    for (start, end, name) in scan_snapshot_spill_paths(content) {
        result.insert(name, content[start..end].to_string());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_stdout_ids_cwd_and_usage() {
        let cwd = "/tmp/acp-snap-cwd-test";
        let raw = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":\"random\",\"result\":{{\"sessionUpdate\":\"usage_update\",\"used\":123,\"path\":\"{cwd}\\\\a\\\\b\"}}}}\n"
        );
        let ctx = NormalizeContext {
            session_ids: vec![],
            cwd: cwd.into(),
            cwd_aliases: vec![],
        };
        let normalized = normalize_stdout(&raw, &ctx, &NormalizeOptions::default()).unwrap();
        assert!(normalized.contains("\"id\":1"));
        assert!(normalized.contains("{{usedTokens}}"));
        assert!(normalized.contains("{{cwd}}/a/b"));
    }

    #[test]
    fn scrubbers_are_idempotent_and_preserve_field_presence() {
        let raw = concat!(
            "{\"type\":\"session\",\"id\":\"s\",\"createdAt\":1,\"cwd\":\"/tmp/x\"}\n",
            "{\"type\":\"system/message\",\"seq\":1,\"time\":2,\"data\":{\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"  hello prompt  \"}]}}}\n",
            "{\"type\":\"request/header\",\"seq\":2,\"time\":3,\"data\":{\"header\":{\"tools\":[{\"name\":\"read\"}]}}}\n"
        );
        let scrubbed = scrub_model_request_bulk(raw).unwrap();
        assert!(scrubbed.contains("{{system}}"));
        assert!(scrubbed.contains("\"tools\":\"{{tools}}\""));
        assert_eq!(scrub_model_request_bulk(&scrubbed).unwrap(), scrubbed);
    }
}
