//! Cross-lane facade: faithful local port of the `normalize.ts` and
//! `seq-ranges.ts` behavior the suite logic consumes.
//!
//! INTEGRATION NOTE: `packages/test-support/session-snapshot/src/normalize.ts`
//! and `packages/core/session/src/seq-ranges.ts` are owned by other migration
//! lanes. This module is a narrow, documented facade implementing exactly the
//! surface `suite.ts` requires (`NormalizeContext`, `normalizeSessionLog`,
//! `extractSnapshotSpillPaths`, `scrubSystemPrompts`, `scrubToolSchemas`,
//! `scrubSessionSnapshot`, `tokenizeSessionFixtureCwd`, `decodeSeqRanges`).
//! When the owning lane lands its crate API, these should be re-exported or
//! replaced by it; the semantics here are a deliberate exact port, not an
//! approximation.

use std::collections::HashSet;

use regex::Regex;
use serde_json::Value;

use super::jsjson::{parse_json, parse_jsonl_records, to_js_json};

const SESSION_ID: &str = "{{sessionId}}";
const MESSAGE_ID: &str = "{{messageId}}";
const USED_TOKENS: &str = "{{usedTokens}}";
const CWD: &str = "{{cwd}}";
const SYSTEM: &str = "{{system}}";
const TOOLS: &str = "{{tools}}";
const EVENT_TIME: &str = "{{eventTime}}";
const EVENT_OMITTED_BYTES: &str = "{{eventOmittedBytes}}";
const SOURCE_SESSION_FORMAT: &str = "{{sourceSessionFormatVersion}}";

fn packed_fixture_row(type_: &str) -> bool {
    matches!(
        type_,
        "text-chunks" | "reasoning-chunks" | "tool-call-chunks"
    )
}

/// Expand a JSON storage-form source sequence array (`decodeSeqRanges`).
///
/// Panics with the oracle's `TypeError` messages on malformed input.
pub fn decode_seq_ranges(value: &Value) -> Vec<u64> {
    let entries = value
        .as_array()
        .unwrap_or_else(|| panic!("sourceEventSeqs must be an array"));
    let mut decoded: Vec<u64> = Vec::new();
    let mut has_range = false;
    let assert_seq = |value: &Value| -> u64 {
        let number = value.as_f64().unwrap_or(f64::NAN);
        if !super::jsjson::is_safe_integer(number) || number < 0.0 {
            panic!("sourceEventSeqs must contain non-negative safe integers");
        }
        number as u64
    };
    for entry in entries {
        if entry.is_number() {
            decoded.push(assert_seq(entry));
            continue;
        }
        let pair = entry
            .as_array()
            .filter(|pair| pair.len() == 2)
            .unwrap_or_else(|| panic!("sourceEventSeqs range entries must be [start, end] pairs"));
        let start = assert_seq(&pair[0]);
        let end = assert_seq(&pair[1]);
        if end < start {
            panic!("sourceEventSeqs ranges require start <= end");
        }
        for seq in start..=end {
            decoded.push(seq);
        }
        has_range = true;
    }
    if has_range {
        let increasing = decoded
            .iter()
            .enumerate()
            .all(|(index, value)| index == 0 || *value > decoded[index - 1]);
        if !increasing {
            panic!("sourceEventSeqs ranges must be strictly increasing");
        }
    }
    decoded
}

/// Inputs the normalizers need to recognize a run's volatile values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizeContext {
    /// The session id(s) the run issued — replaced with `{{sessionId}}`.
    pub session_ids: Vec<String>,
    /// The generated cwd the run used — replaced with `{{cwd}}`.
    pub cwd: String,
    /// Other filesystem spellings of the same cwd.
    pub cwd_aliases: Vec<String>,
}

/// How cwd-rooted path separators are represented after the cwd is tokenized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CwdPathMode {
    /// `/` separators for shared goldens.
    #[default]
    Canonical,
    /// Captured separators preserved for a platform-specific golden.
    Native,
}

/// Optional controls shared by stdout and session-log normalization.
#[derive(Debug, Clone, Copy, Default)]
pub struct NormalizeOptions {
    /// Use `/` for shared goldens, or preserve captured separators.
    pub cwd_path_mode: CwdPathMode,
    /// Keep already-redacted typed ids and arbitrary UUID-like prose unchanged.
    pub preserve_identity: bool,
}

/// One entry of a last-write-wins string map retaining first-insertion order,
/// mirroring JavaScript `Map` iteration semantics.
#[derive(Debug, Default)]
pub struct OrderedStringMap {
    entries: Vec<(String, String)>,
}

impl OrderedStringMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or overwrite; an existing key keeps its original position.
    pub fn set(&mut self, key: String, value: String) {
        if let Some(entry) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = value;
        } else {
            self.entries.push((key, value));
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

fn snapshot_spill_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?P<path>(?:[A-Za-z]:)?[\\/]+(?:tmp|t)[\\/]+(?:dsh-acp-snap-[0-9a-f]{9}|dsh-acp-snapshot-spill)[\\/]+session-[0-9a-f]{12}[\\/]+[0-9a-f]{12}-(?P<name>[A-Za-z0-9._~-]+?))(?P<term>\. Use read with offset/limit|[\s)"]|\\+"|$)"#,
        )
        .expect("snapshot spill regex compiles")
    })
}

fn local_spill_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?P<path>\{\{cwd\}\}[\\/]+\.spill[\\/]+session-[0-9a-f]{12}[\\/]+[0-9a-f]{12}-(?P<name>[A-Za-z0-9._~-]+?))(?P<term>\. Use read with offset/limit|[\s)"]|\\+"|$)"#,
        )
        .expect("local spill regex compiles")
    })
}

/// Extract every snapshot-mode spill path from a session log, keyed by spill
/// filename (last match wins per name, first-insertion iteration order).
pub fn extract_snapshot_spill_paths(content: &str) -> OrderedStringMap {
    let mut result = OrderedStringMap::new();
    for captures in snapshot_spill_regex().captures_iter(content) {
        let name = captures
            .name("name")
            .expect("required group")
            .as_str()
            .to_string();
        let path = captures
            .name("path")
            .expect("required group")
            .as_str()
            .to_string();
        result.set(name, path);
    }
    result
}

fn is_path_text_boundary(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '<' | '>'
                | '\''
                | '"'
                | '`'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | ','
                | ';'
                | ':'
                | '!'
                | '?'
                | '='
        )
}

/// Whether `prefix` ends with a `file://` or `file:///` URI prefix that starts
/// at a scheme boundary (`FILE_URI_PATH_PREFIX_RE`).
fn ends_at_file_uri_prefix(prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    for needle in ["file:///", "file://"] {
        if lower.ends_with(needle) {
            let before = &lower[..lower.len() - needle.len()];
            return before.is_empty()
                || before
                    .chars()
                    .last()
                    .is_none_or(|c| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')));
        }
    }
    false
}

/// Whether an embedded cwd match starts and ends at a path/text boundary.
fn is_cwd_match(value: &str, start: usize, length: usize) -> bool {
    let before = value[..start].chars().next_back();
    let after = value[start + length..].chars().next();
    let after_punctuation = value[start + length..].chars().nth(1);
    let starts_at_boundary =
        before.is_none_or(is_path_text_boundary) || ends_at_file_uri_prefix(&value[..start]);
    let ends_at_boundary = after.is_none()
        || after == Some('/')
        || after == Some('\\')
        || after.is_some_and(is_path_text_boundary)
        || (after == Some('.') && after_punctuation.is_none_or(is_path_text_boundary));
    starts_at_boundary && ends_at_boundary
}

/// Replace one cwd spelling without matching a longer path segment that
/// merely shares its prefix.
fn replace_cwd_spelling(value: &str, spelling: &str, replacement: &str) -> String {
    let mut cursor = 0;
    let mut out = String::new();
    while cursor < value.len() {
        let Some(offset) = value[cursor..].find(spelling) else {
            out.push_str(&value[cursor..]);
            return out;
        };
        let start = cursor + offset;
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

/// Return every known spelling of the generated cwd, most specific first.
fn cwd_spellings(ctx: &NormalizeContext) -> Vec<String> {
    let mut spellings: Vec<String> = Vec::new();
    for spelling in std::iter::once(&ctx.cwd).chain(ctx.cwd_aliases.iter()) {
        if !spelling.is_empty() && !spellings.contains(spelling) {
            spellings.push(spelling.clone());
        }
    }
    let mut all: Vec<String> = spellings.clone();
    for spelling in &spellings {
        if spelling.starts_with('/') && !spelling.starts_with("/private/") {
            let alias = format!("/private{spelling}");
            if !all.contains(&alias) {
                all.push(alias);
            }
        }
    }
    all.sort_by_key(|spelling| std::cmp::Reverse(spelling.len()));
    all
}

/// Replace every known cwd spelling with one stable token.
fn replace_cwd(value: &str, ctx: &NormalizeContext, replacement: &str) -> String {
    let mut out = value.to_string();
    for spelling in cwd_spellings(ctx) {
        out = replace_cwd_spelling(&out, &spelling, replacement);
    }
    out
}

fn canonicalize_embedded_paths(value: &str) -> String {
    use std::sync::OnceLock;
    static PATH_TAG: OnceLock<Regex> = OnceLock::new();
    static ADDITIONAL: OnceLock<Regex> = OnceLock::new();
    let path_tag = PATH_TAG.get_or_init(|| Regex::new(r"(<path>)([^<]*)(</path>)").unwrap());
    let additional = ADDITIONAL
        .get_or_init(|| Regex::new(r"(Additional instructions from: )([^\r\n]+)").unwrap());
    let step = path_tag.replace_all(value, |caps: &regex::Captures| {
        format!("{}{}{}", &caps[1], caps[2].replace('\\', "/"), &caps[3])
    });
    additional
        .replace_all(&step, |caps: &regex::Captures| {
            format!("{}{}", &caps[1], caps[2].replace('\\', "/"))
        })
        .into_owned()
}

fn replace_spill_tokens(out: &str) -> String {
    let step = local_spill_regex().replace_all(out, |caps: &regex::Captures| {
        format!(
            "{{{{spillLocator:{}}}}}{}",
            caps.name("name").expect("required").as_str(),
            caps.name("term").expect("required").as_str()
        )
    });
    snapshot_spill_regex()
        .replace_all(&step, |caps: &regex::Captures| {
            format!(
                "{{{{spillLocator:{}}}}}{}",
                caps.name("name").expect("required").as_str(),
                caps.name("term").expect("required").as_str()
            )
        })
        .into_owned()
}

fn event_read_target_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?m)^Session [^\r\n]+ — [^\r\n]+\r?\nTarget event seq \d+:\r?\n```json\r?\n\{\r?\n[\s\S]*?(?P<term>\r?\n```(?:\r?\n|$)|\r?\n\r?\n\(Omitted )",
        )
        .expect("event-read target regex compiles")
    })
}

fn scrub_event_read_region(target: &str) -> String {
    use std::sync::OnceLock;
    static EMBEDDED_TIME: OnceLock<Regex> = OnceLock::new();
    static OMITTED: OnceLock<Regex> = OnceLock::new();
    let embedded = EMBEDDED_TIME.get_or_init(|| {
        Regex::new(r#"(?m)^(  "time": )\d+(,\r?$)"#).expect("embedded time regex compiles")
    });
    let omitted = OMITTED.get_or_init(|| {
        Regex::new(r"(\r?\n\r?\n\(Omitted )\d+( bytes\.)").expect("omitted bytes regex compiles")
    });
    let step = embedded.replace_all(target, |caps: &regex::Captures| {
        format!("{}{}{}", &caps[1], EVENT_TIME, &caps[2])
    });
    omitted
        .replace_all(&step, |caps: &regex::Captures| {
            format!("{}{}{}", &caps[1], EVENT_OMITTED_BYTES, &caps[2])
        })
        .into_owned()
}

fn uuid_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
            .expect("uuid regex compiles")
    })
}

fn uuid_anchored_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
            .expect("anchored uuid regex compiles")
    })
}

/// Canonical UUID spelling minted for ordinary message identities.
pub fn is_uuid(text: &str) -> bool {
    uuid_anchored_regex().is_match(text)
}

fn short_job_id_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)-[0-9a-f]{16}$").expect("short job id regex compiles"))
}

fn cwd_rooted_path_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"\{\{cwd\}\}(?:[\\/][^\s<>"'`]+)+"#).expect("cwd rooted path regex compiles")
    })
}

/// Replace cwd, session ids, and any stray UUID with stable tokens in a string.
fn scrub_string(
    value: &str,
    ctx: &NormalizeContext,
    cwd_path_mode: CwdPathMode,
    preserve_identity: bool,
) -> String {
    let mut out = replace_cwd(value, ctx, CWD);
    out = out.replace(&format!("/private{CWD}"), CWD);
    if cwd_path_mode == CwdPathMode::Canonical {
        out = cwd_rooted_path_regex()
            .replace_all(&out, |caps: &regex::Captures| caps[0].replace('\\', "/"))
            .into_owned();
        out = canonicalize_embedded_paths(&out);
    }
    out = replace_spill_tokens(&out);
    if let Some(captures) = event_read_target_regex().captures(&out) {
        // The oracle's region regex carries no /g flag: only the first target
        // region is rewritten.
        let whole = captures.get(0).expect("whole match");
        let target_len =
            whole.as_str().len() - captures.name("term").expect("required").as_str().len();
        let (region, terminator) = whole.as_str().split_at(target_len);
        let replacement = format!("{}{}", scrub_event_read_region(region), terminator);
        out = format!(
            "{}{}{}",
            &out[..whole.start()],
            replacement,
            &out[whole.end()..]
        );
    }
    if !preserve_identity {
        for id in &ctx.session_ids {
            out = out.replace(id.as_str(), SESSION_ID);
        }
        out = uuid_regex().replace_all(&out, SESSION_ID).into_owned();
    }
    out
}

/// Recursively scrub a parsed JSON value (strings replaced; structure kept).
fn scrub_value(
    value: &Value,
    ctx: &NormalizeContext,
    cwd_path_mode: CwdPathMode,
    preserve_identity: bool,
    key: Option<&str>,
) -> Value {
    match value {
        Value::String(text) => {
            if !preserve_identity && key == Some("messageId") {
                return Value::String(MESSAGE_ID.to_string());
            }
            let scrubbed = scrub_string(text, ctx, cwd_path_mode, preserve_identity);
            let scrubbed = if cwd_path_mode == CwdPathMode::Canonical && key == Some("path") {
                scrubbed.replace('\\', "/")
            } else {
                scrubbed
            };
            Value::String(scrubbed)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| scrub_value(item, ctx, cwd_path_mode, preserve_identity, None))
                .collect(),
        ),
        Value::Object(fields) => {
            let mut out = serde_json::Map::new();
            for (k, item) in fields {
                out.insert(
                    k.clone(),
                    scrub_value(item, ctx, cwd_path_mode, preserve_identity, Some(k)),
                );
            }
            if fields.get("sessionUpdate").and_then(Value::as_str) == Some("usage_update")
                && fields.get("used").is_some_and(Value::is_number)
            {
                out.insert("used".to_string(), Value::String(USED_TOKENS.to_string()));
            }
            Value::Object(out)
        }
        scalar => scalar.clone(),
    }
}

fn zero_number_field(object: &mut serde_json::Map<String, Value>, key: &str) {
    if object.contains_key(key) {
        object.insert(key.to_string(), Value::from(0));
    }
}

fn zero_numeric_fields(value: &mut Value, keys: &[&str]) {
    if let Value::Object(fields) = value {
        for key in keys {
            if fields.get(*key).is_some_and(Value::is_number) {
                fields.insert((*key).to_string(), Value::from(0));
            }
        }
    }
}

/// Normalize service-owned feedback clocks without touching user-authored payloads.
fn normalize_feedback_clocks(record: &mut Value) {
    if record.get("type").and_then(Value::as_str) != Some("feedback/message-put") {
        return;
    }
    let Some(data) = record.get_mut("data") else {
        return;
    };
    let Some(item) = data.get_mut("item") else {
        return;
    };
    if let Value::Object(clocks) = item {
        for key in ["createdAt", "updatedAt"] {
            if clocks.contains_key(key) {
                clocks.insert(key.to_string(), Value::from(0));
            }
        }
    }
}

/// Normalize only Timeline-owned task clocks and their card receipts.
fn normalize_timeline_clocks(record: &mut Value) {
    let type_ = record
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(data) = record.get_mut("data") else {
        return;
    };
    if !data.is_object() {
        return;
    }
    if type_.as_deref() == Some("plugin:timeline/tree") {
        let tree_exists = data.get("tree").is_some();
        if tree_exists {
            if let Some(tree) = data.get_mut("tree") {
                zero_numeric_fields(tree, &["createdAt", "lastTaskUpdate"]);
                if let Some(tasks) = tree.get_mut("tasks").and_then(Value::as_array_mut) {
                    for task in tasks {
                        zero_numeric_fields(task, &["createdAt", "updatedAt"]);
                    }
                }
            }
        }
        if let Some(receipt) = data.get_mut("receipt") {
            zero_numeric_fields(receipt, &["at", "previousAt"]);
        }
    } else if type_.as_deref() == Some("tool/result") {
        let timeline_present = data
            .get("meta")
            .and_then(|meta| meta.get("timeline"))
            .is_some();
        if timeline_present {
            if let Some(timeline) = data
                .get_mut("meta")
                .and_then(|meta| meta.get_mut("timeline"))
            {
                zero_numeric_fields(timeline, &["at", "previousAt"]);
            }
        }
    }
}

fn replace_jobs_in_value(value: &Value, job_tokens: &[(String, String)]) -> Value {
    match value {
        Value::String(text) => {
            let mut out = text.clone();
            for (id, token) in job_tokens {
                out = out.replace(id.as_str(), token);
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| replace_jobs_in_value(item, job_tokens))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), replace_jobs_in_value(item, job_tokens)))
                .collect(),
        ),
        scalar => scalar.clone(),
    }
}

/// Normalize a session JSONL log into a stable expected output (`normalizeSessionLog`).
///
/// The header line's volatile fields are zeroed/scrubbed; event, packed-row,
/// embedded stream, goal lifecycle, and catalog child-creation clocks are
/// zeroed; volatile strings are scrubbed. Output is compact JSONL in the same
/// shape as the input.
pub fn normalize_session_log(raw_log: &str, ctx: &NormalizeContext) -> String {
    normalize_session_log_with_options(raw_log, ctx, &NormalizeOptions::default())
}

/// `normalizeSessionLog` with explicit separator and identity controls.
pub fn normalize_session_log_with_options(
    raw_log: &str,
    ctx: &NormalizeContext,
    options: &NormalizeOptions,
) -> String {
    let cwd_path_mode = options.cwd_path_mode;
    let preserve_identity = options.preserve_identity;
    let parsed = parse_jsonl_records(raw_log);
    let mut job_tokens: Vec<(String, String)> = Vec::new();
    if !preserve_identity {
        use std::sync::OnceLock;
        static RESERVED: OnceLock<Regex> = OnceLock::new();
        let reserved_re = RESERVED.get_or_init(|| {
            Regex::new(r"\{\{id:[1-9]\d*\}\}").expect("reserved token regex compiles")
        });
        let reserved: HashSet<String> = reserved_re
            .find_iter(raw_log)
            .map(|m| m.as_str().to_string())
            .collect();
        let mut next_job_token = 1u64;
        for record in &parsed {
            let type_ = record.get("type").and_then(Value::as_str);
            if type_ != Some("job/registered") && type_ != Some("job/settled") {
                continue;
            }
            let Some(id) = record
                .get("data")
                .filter(|data| data.is_object())
                .and_then(|data| data.get("jobId"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let looks_like_job = uuid_regex().is_match(id) || short_job_id_regex().is_match(id);
            if !looks_like_job || job_tokens.iter().any(|(existing, _)| existing == id) {
                continue;
            }
            let token = loop {
                let candidate = format!("{{{{id:{next_job_token}}}}}");
                next_job_token += 1;
                if !reserved.contains(&candidate) {
                    break candidate;
                }
            };
            job_tokens.push((id.to_string(), token));
        }
    }
    let records: Vec<Value> = parsed
        .iter()
        .map(|raw| {
            let mut record = if job_tokens.is_empty() {
                raw.clone()
            } else {
                replace_jobs_in_value(raw, &job_tokens)
            };
            let type_ = record
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string);
            if type_.as_deref() == Some("session") {
                if let Value::Object(fields) = &mut record {
                    zero_number_field(fields, "createdAt");
                }
            } else if type_.as_deref().is_some_and(packed_fixture_row) {
                if let Value::Object(fields) = &mut record {
                    zero_number_field(fields, "time0");
                }
                if let Some(data) = record.get_mut("data") {
                    if let Some(dt) = data.get_mut("dt").and_then(Value::as_array_mut) {
                        for gap in dt.iter_mut() {
                            *gap = Value::from(0);
                        }
                    }
                }
            } else if let Value::Object(fields) = &mut record {
                zero_number_field(fields, "time");
            }
            if matches!(
                type_.as_deref(),
                Some("assistant/message") | Some("assistant/attempt")
            ) {
                let stream_present = record
                    .get("data")
                    .filter(|data| data.is_object())
                    .and_then(|data| data.get("stream"))
                    .is_some_and(Value::is_array);
                if stream_present {
                    if let Some(stream) = record
                        .get_mut("data")
                        .and_then(|data| data.get_mut("stream"))
                        .and_then(Value::as_array_mut)
                    {
                        for member in stream.iter_mut() {
                            if let Value::Object(timed) = member {
                                for key in ["time", "time0"] {
                                    if timed.get(key).is_some_and(Value::is_number) {
                                        timed.insert(key.to_string(), Value::from(0));
                                    }
                                }
                                if let Some(dt) = timed.get_mut("dt").and_then(Value::as_array_mut)
                                {
                                    for gap in dt.iter_mut() {
                                        *gap = Value::from(0);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if type_.as_deref() == Some("hook/result") {
                if let Some(data) = record.get_mut("data").filter(|data| data.is_object()) {
                    if let Value::Object(fields) = data {
                        if fields.contains_key("durationMs") {
                            fields.insert("durationMs".to_string(), Value::from(0));
                        }
                    }
                }
            }
            normalize_feedback_clocks(&mut record);
            normalize_timeline_clocks(&mut record);
            if matches!(
                type_.as_deref(),
                Some("job/registered") | Some("job/settled")
            ) {
                if let Some(data) = record.get_mut("data").filter(|data| data.is_object()) {
                    if let Value::Object(fields) = data {
                        zero_number_field(fields, "startedAt");
                        zero_number_field(fields, "finishedAt");
                    }
                }
            }
            if type_.as_deref() == Some("goal/change") {
                if let Some(data) = record.get_mut("data").filter(|data| data.is_object()) {
                    if let Value::Object(fields) = data {
                        zero_number_field(fields, "createdAt");
                        zero_number_field(fields, "updatedAt");
                    }
                }
            }
            if type_.as_deref() == Some("subagent/catalog") {
                if let Some(data) = record.get_mut("data").filter(|data| data.is_object()) {
                    if let Value::Object(fields) = data {
                        zero_number_field(fields, "childCreatedAt");
                    }
                }
            }
            if let Value::Object(fields) = &mut record {
                if fields.contains_key("sourceEventSeqs") {
                    let decoded = decode_seq_ranges(&fields["sourceEventSeqs"]);
                    fields.insert(
                        "sourceEventSeqs".to_string(),
                        Value::Array(decoded.into_iter().map(Value::from).collect()),
                    );
                }
            }
            scrub_value(&record, ctx, cwd_path_mode, preserve_identity, None)
        })
        .collect();
    let mut out = records
        .iter()
        .map(to_js_json)
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

/// Tokenize system text while retaining whitespace separators and attribution.
fn scrub_system_prompt(data: &mut Value) -> bool {
    let Some(message) = data.get_mut("message") else {
        return false;
    };
    if !message.is_object() {
        return false;
    }
    let content_present = message.get("content").is_some_and(Value::is_array);
    if !content_present {
        return false;
    }
    let mut changed = false;
    if let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) {
        for block in blocks.iter_mut() {
            let text = block
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string);
            let Some(text) = text else { continue };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(start) = text.find(trimmed) else {
                continue;
            };
            let replaced = format!(
                "{}{}{}",
                &text[..start],
                SYSTEM,
                &text[start + trimmed.len()..]
            );
            if let Value::Object(fields) = block {
                fields.insert("text".to_string(), Value::String(replaced));
                changed = true;
            }
        }
    }
    changed
}

/// Transform the selected model-request payloads (`scrubModelRequestContent`).
fn scrub_model_request_content(raw_log: &str, system: bool, tools: bool) -> String {
    let lines: Vec<&str> = raw_log.split('\n').collect();
    let records: Vec<Option<Value>> = lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                None
            } else {
                Some(parse_json(line))
            }
        })
        .collect();
    let retain_tool_names = records
        .iter()
        .flatten()
        .any(|record| record.get("type").and_then(Value::as_str) == Some("developer/message"));
    let out: Vec<String> = lines
        .iter()
        .zip(records.iter())
        .map(|(line, record)| {
            let Some(record) = record else {
                return (*line).to_string();
            };
            let mut record = record.clone();
            let type_ = record
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string);
            if !record.get("data").is_some_and(Value::is_object) {
                return (*line).to_string();
            }
            if system && type_.as_deref() == Some("system/message") {
                let data = record.get_mut("data").expect("checked object");
                return if scrub_system_prompt(data) {
                    to_js_json(&record)
                } else {
                    (*line).to_string()
                };
            }
            if tools && type_.as_deref() == Some("request/header") {
                let header_present = record
                    .get("data")
                    .and_then(|data| data.get("header"))
                    .is_some_and(|header| header.is_object() && header.get("tools").is_some());
                if !header_present {
                    return (*line).to_string();
                }
                let header = record
                    .get_mut("data")
                    .and_then(|data| data.get_mut("header"))
                    .expect("checked present");
                let replacement =
                    if retain_tool_names && header.get("tools").is_some_and(Value::is_array) {
                        let names = header
                            .get("tools")
                            .and_then(Value::as_array)
                            .expect("checked array")
                            .iter()
                            .map(|tool| {
                                if let Some(name) = tool.as_str() {
                                    Value::String(name.to_string())
                                } else {
                                    tool.get("name").cloned().unwrap_or(Value::Null)
                                }
                            })
                            .collect();
                        Value::Array(names)
                    } else {
                        Value::String(TOOLS.to_string())
                    };
                if let Value::Object(fields) = header {
                    fields.insert("tools".to_string(), replacement);
                }
                return to_js_json(&record);
            }
            (*line).to_string()
        })
        .collect();
    out.join("\n")
}

/// Replace system text with `{{system}}`, preserving surrounding whitespace
/// and separator blocks. Idempotent (`scrubSystemPrompts`).
pub fn scrub_system_prompts(raw_log: &str) -> String {
    scrub_model_request_content(raw_log, true, false)
}

/// Replace tool schemas in full request-header snapshots with `{{tools}}`
/// tokens while retaining field presence (`scrubToolSchemas`).
pub fn scrub_tool_schemas(raw_log: &str) -> String {
    scrub_model_request_content(raw_log, false, true)
}

/// Replace all bulky model-request content with stable tokens (`scrubModelRequestBulk`).
pub fn scrub_model_request_bulk(raw_log: &str) -> String {
    scrub_model_request_content(raw_log, true, true)
}

fn omit_fixture_envelope(record: &mut Value) {
    if let Value::Object(fields) = record {
        for key in ["seq", "time", "seq0", "time0"] {
            fields.shift_remove(key);
        }
    }
}

/// Project a persisted session log while tokenizing prompt text and schema
/// bulk (`scrubSessionSnapshot`).
pub fn scrub_session_snapshot(raw_log: &str) -> String {
    let scrubbed = scrub_model_request_bulk(raw_log);
    let mut record_index = 0usize;
    scrubbed
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                return line.to_string();
            }
            let mut record = parse_json(line);
            record_index += 1;
            if record_index == 1 {
                if record.get("type").and_then(Value::as_str) != Some("session") {
                    panic!("session snapshot must start with a session header");
                }
                return line.to_string();
            }
            omit_fixture_envelope(&mut record);
            if let Value::Object(fields) = &mut record {
                if fields.contains_key("sourceEventSeqs") {
                    let decoded = decode_seq_ranges(&fields["sourceEventSeqs"]);
                    fields.insert(
                        "sourceEventSeqs".to_string(),
                        Value::Array(decoded.into_iter().map(Value::from).collect()),
                    );
                }
            }
            normalize_feedback_clocks(&mut record);
            normalize_timeline_clocks(&mut record);
            to_js_json(&record)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn tokenize_fixture_value(value: &Value, ctx: &NormalizeContext, basename: &str) -> Value {
    match value {
        Value::String(text) => Value::String(tokenize_fixture_string(text, ctx, basename)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| tokenize_fixture_value(item, ctx, basename))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), tokenize_fixture_value(item, ctx, basename)))
                .collect(),
        ),
        scalar => scalar.clone(),
    }
}

/// Replace any absolute spelling whose final segment is the generated cwd basename.
fn tokenize_fixture_string(value: &str, ctx: &NormalizeContext, basename: &str) -> String {
    let exact = replace_cwd(value, ctx, CWD);
    let pattern = format!(
        r#"(?P<path>(?:[A-Za-z]:)?[\\/](?:[^\\/\s<>"]+[\\/])*{})(?P<term>$|[\\/\s<>'"()\[\]{{}},;:!?=])"#,
        regex::escape(basename)
    );
    let re = Regex::new(&pattern).expect("absolute cwd regex compiles");
    let replaced = re
        .replace_all(&exact, |caps: &regex::Captures| {
            format!("{}{}", CWD, caps.name("term").expect("required").as_str())
        })
        .into_owned();
    replaced.replace(&format!("/private{CWD}"), CWD)
}

/// Store one generated workspace as `{{cwd}}` while retaining every other
/// session value (`tokenizeSessionFixtureCwd`).
pub fn tokenize_session_fixture_cwd(raw_log: &str, workspace_cwd: Option<&str>) -> String {
    let lines: Vec<&str> = raw_log.split('\n').collect();
    let first_line = lines.iter().find(|line| !line.trim().is_empty());
    let header_cwd = first_line
        .and_then(|line| {
            let header = parse_json(line);
            header
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let cwd = workspace_cwd.map(str::to_string).unwrap_or(header_cwd);
    let basename = cwd.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    if basename.is_empty() {
        panic!("acp-snapshot: cannot tokenize a cwd without a basename");
    }
    let ctx = NormalizeContext {
        session_ids: Vec::new(),
        cwd,
        cwd_aliases: Vec::new(),
    };
    lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                (*line).to_string()
            } else {
                to_js_json(&tokenize_fixture_value(&parse_json(line), &ctx, &basename))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Omit the artifact header generation after official migration for comparison
/// (`normalizeSessionFormatMetadata`).
pub fn normalize_session_format_metadata(raw_log: &str, source_version: Option<u64>) -> String {
    raw_log
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                return line.to_string();
            }
            let mut record = parse_json(line);
            let type_ = record
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string);
            if type_.as_deref() == Some("session")
                && record
                    .as_object()
                    .is_some_and(|fields| fields.contains_key("version"))
            {
                if let Value::Object(fields) = &mut record {
                    fields.shift_remove("version");
                }
                return to_js_json(&record);
            }
            if source_version.is_some()
                && type_.as_deref() == Some("session-log-deepseek/delivery-accepted")
            {
                let matches_generation = record
                    .get("data")
                    .and_then(|data| data.get("sessionFormatVersion"))
                    .and_then(Value::as_u64)
                    == source_version;
                if !matches_generation {
                    return line.to_string();
                }
                if let Some(data) = record.get_mut("data") {
                    if let Value::Object(fields) = data {
                        fields.insert(
                            "sessionFormatVersion".to_string(),
                            Value::String(SOURCE_SESSION_FORMAT.to_string()),
                        );
                    }
                }
                return to_js_json(&record);
            }
            line.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Serialize parsed JSON by value rather than insertion order (`canonicalJson`).
pub fn canonical_json(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let inner: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", inner.join(","))
        }
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            let inner: Vec<String> = keys
                .iter()
                .map(|key| {
                    let mut key_text = String::new();
                    super::jsjson::write_js_string(key, &mut key_text);
                    format!("{}:{}", key_text, canonical_json(&fields[*key]))
                })
                .collect();
            format!("{{{}}}", inner.join(","))
        }
        scalar => to_js_json(scalar),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decode_ranges_expands_pairs() {
        let decoded = decode_seq_ranges(&json!([1, [3, 5], 9]));
        assert_eq!(decoded, vec![1, 3, 4, 5, 9]);
    }

    #[test]
    fn normalize_zeroes_event_times_and_scrubs_cwd() {
        let log = concat!(
            r#"{"type":"session","id":"s","createdAt":123,"cwd":"/tmp/work"}"#,
            "\n",
            r#"{"type":"user/message","time":99,"data":{"text":"/tmp/work/file.txt"}}"#,
            "\n"
        );
        let ctx = NormalizeContext {
            session_ids: vec![],
            cwd: "/tmp/work".into(),
            cwd_aliases: vec![],
        };
        let out = normalize_session_log(log, &ctx);
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].contains("\"createdAt\":0"));
        assert!(lines[1].contains("\"time\":0"));
        assert!(lines[1].contains("{{cwd}}/file.txt"));
    }

    #[test]
    fn scrub_system_prompts_is_idempotent_and_preserves_whitespace() {
        let log = concat!(
            r#"{"type":"session","id":"s","createdAt":0,"cwd":"/tmp/x"}"#,
            "\n",
            r#"{"type":"system/message","data":{"message":{"content":[{"text":"  hello world  "}]}}}"#,
            "\n"
        );
        let once = scrub_system_prompts(log);
        assert!(once.contains("  {{system}}  "));
        assert_eq!(scrub_system_prompts(&once), once);
    }

    #[test]
    fn scrub_tool_schemas_tokenizes_without_developer_messages() {
        let log = concat!(
            r#"{"type":"session","id":"s","createdAt":0,"cwd":"/x"}"#,
            "\n",
            r#"{"type":"request/header","data":{"header":{"tools":[{"name":"read"}],"model":"m"},"reason":"initial"}}"#,
            "\n"
        );
        let out = scrub_tool_schemas(log);
        assert!(out.contains("\"tools\":\"{{tools}}\""));
        assert!(out.contains("\"model\":\"m\""));
    }

    #[test]
    fn extract_spill_paths_keys_by_filename() {
        let content = r#"noise /tmp/dsh-acp-snap-abcd12345/session-abcdef012345/0123456789ab-output.txt. Use read with offset/limit end"#;
        let paths = extract_snapshot_spill_paths(content);
        assert_eq!(
            paths.get("output.txt"),
            Some("/tmp/dsh-acp-snap-abcd12345/session-abcdef012345/0123456789ab-output.txt")
        );
    }

    #[test]
    fn tokenize_fixture_rewrites_cwd_and_aliases() {
        let log = concat!(
            r#"{"type":"session","id":"s","createdAt":0,"cwd":"/tmp/dsh-abc123"}"#,
            "\n",
            r#"{"type":"x","data":{"p":"/private/tmp/dsh-abc123/f.txt","q":"/tmp/dsh-abc123"}}"#,
            "\n"
        );
        let out = tokenize_session_fixture_cwd(log, None);
        assert!(out.contains("\"p\":\"{{cwd}}/f.txt\""), "{out}");
        assert!(out.contains("\"q\":\"{{cwd}}\""), "{out}");
    }
}
