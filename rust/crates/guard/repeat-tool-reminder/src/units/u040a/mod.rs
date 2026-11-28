//! Migration unit `u040a`: Rust port of `packages/guard/repeat-tool-reminder/src/index.ts`.
//!
//! Advisory per-agent detector for model-direct repeat calls. It enriches
//! post-execute decisions with logged model context without vetoing or
//! rewriting calls.
//!
//! ## Cross-lane facades
//!
//! The TypeScript oracle imports `Agent`, `PreStepDecision`, `UserMessage`,
//! `PostToolDecision`, `ToolExecution`, and `createUserMessage` from the
//! `dsh-agent`, `dsh-session`, `dsh-llm`, and `dsh-tools` lanes, none of which
//! expose these types in the Rust workspace yet. This unit therefore defines
//! narrow local facades ([`ToolExecution`], [`PostExecuteEvent`],
//! [`PostToolDecision`], [`PreStepMessage`], [`UserMessage`], [`MessageSource`])
//! documenting exactly what the guard needs from each owning lane. Integration
//! replaces the facades with the real lane types; the guard logic itself is
//! complete and behavior-faithful.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::Hash;
use std::sync::Mutex;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Plugin name, matching the TypeScript `name` export.
pub const NAME: &str = "repeat-tool-reminder";

/**
 * The gentle first-threshold reminder. Keyed to `thresholds[0]`, not a literal
 * count, so a custom first threshold keeps the gentle-then-detailed escalation.
 */
const GENTLE_REMINDER: &str = "You are repeating the exact same tool call with identical arguments. \
Carefully analyze the previous result before calling again: if the task is \
not complete, try a different approach or different arguments instead of \
repeating the call.";

/// The detailed later-threshold reminder naming the tool, the run length, and the canonical arguments.
fn detailed_reminder(tool_name: &str, count: u64, canonical_arguments: &str) -> String {
    format!(
        "Repeated tool call detected:\n\
         - tool: {tool_name}\n\
         - consecutive_calls: {count}\n\
         - arguments: {canonical_arguments}\n\
         The repeated calls are not making progress. Do not call this tool with \
         these exact arguments again. Inspect the latest result and choose a \
         different action, different arguments, or finish the task if enough \
         evidence has been gathered."
    )
}

/// Plugin configuration surface, mirroring the schemastery `Config` schema.
///
/// Numeric fields are `f64` because the oracle validates integer-ness at load
/// time with fail-loud errors rather than at schema coercion; a non-integer
/// must produce the exact validation message, not a generic decode failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Consecutive-repeat counts that trigger a reminder (default `[3, 5, 8]`).
    #[serde(default = "default_thresholds")]
    pub thresholds: Vec<f64>,
    /// Tool-name patterns to track; empty means every tool is tracked.
    #[serde(default)]
    pub include: Vec<String>,
    /// Tool-name patterns transparent to the chain (neither count nor reset).
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Maximum characters of canonical arguments quoted in the detailed reminder (default 500).
    #[serde(default = "default_arguments_preview_chars")]
    pub arguments_preview_chars: f64,
}

fn default_thresholds() -> Vec<f64> {
    vec![3.0, 5.0, 8.0]
}

fn default_arguments_preview_chars() -> f64 {
    500.0
}

impl Default for Config {
    fn default() -> Self {
        Self {
            thresholds: default_thresholds(),
            include: Vec::new(),
            exclude: Vec::new(),
            arguments_preview_chars: default_arguments_preview_chars(),
        }
    }
}

/// Fail-loud load-time configuration error, carrying the exact oracle message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ConfigError(pub String);

// ---------------------------------------------------------------------------
// Canonicalization
// ---------------------------------------------------------------------------

/// Compare two object keys the way JavaScript's `Array.prototype.sort`
/// orders `Object.keys`: by UTF-16 code units, which differs from Rust's
/// byte-wise `str` ordering for astral characters relative to U+E000..U+FFFF.
fn utf16_key_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Escape a string content exactly as `JSON.stringify` does: raw non-ASCII,
/// `\"`, `\\`, the short escapes `\b \t \n \f \r`, and lowercase `\u00xx`
/// for the remaining control characters.
fn write_json_string_content(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => {
                write!(out, "\\u{:04x}", c as u32).expect("writing to String cannot fail");
            }
            c => out.push(c),
        }
    }
}

fn write_json_string(out: &mut String, text: &str) {
    out.push('"');
    write_json_string_content(out, text);
    out.push('"');
}

/// Format an `f64` exactly as JavaScript's number-to-string conversion does
/// (ECMA-262 `Number::toString` radix 10), which is what `JSON.stringify`
/// emits: shortest round-trip digits, decimal notation in `1e-7 <= |n| < 1e21`,
/// exponential notation outside it, and no trailing `.0` for integral values.
fn write_js_f64(out: &mut String, value: f64) {
    if value == 0.0 {
        // Covers -0.0, which JavaScript stringifies as "0".
        out.push('0');
        return;
    }
    if !value.is_finite() {
        // `JSON.stringify` writes `null` for non-finite numbers. Unreachable
        // from parsed JSON but cheap to keep exact.
        out.push_str("null");
        return;
    }
    if value < 0.0 {
        out.push('-');
    }
    // Rust's LowerExp formatting produces shortest round-trip digits with one
    // digit before the decimal point and a bare signed exponent.
    let sci = format!("{:e}", value.abs());
    let (mantissa, exponent) = sci.split_once('e').expect("LowerExp always contains 'e'");
    let exponent: i32 = exponent.parse().expect("LowerExp exponent is an integer");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    // `n` is the decimal point position: value = 0.digits * 10^n with k significant digits.
    let n = exponent + 1;
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        let split = n as usize;
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        let exp = n - 1;
        if exp >= 0 {
            out.push('+');
        }
        write!(out, "{exp}").expect("writing to String cannot fail");
    }
}

fn write_canonical(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => {
            if let Some(unsigned) = number.as_u64() {
                write!(out, "{unsigned}").expect("writing to String cannot fail");
            } else if let Some(signed) = number.as_i64() {
                write!(out, "{signed}").expect("writing to String cannot fail");
            } else if let Some(float) = number.as_f64() {
                write_js_f64(out, float);
            }
        }
        Value::String(text) => write_json_string(out, text),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(out, item);
            }
            out.push(']');
        }
        Value::Object(entries) => {
            out.push('{');
            let mut keys: Vec<&String> = entries.keys().collect();
            keys.sort_by(|a, b| utf16_key_cmp(a, b));
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_json_string(out, key);
                out.push(':');
                write_canonical(out, &entries[*key]);
            }
            out.push('}');
        }
    }
}

/// Canonical string form of a call's arguments: deep key-sort, then stringify.
///
/// The key sort is a full deep ordering, so two argument objects that differ
/// only in property order canonicalize identically. Matches the oracle's
/// `sortJsonValue` + `JSON.stringify` pair, including JavaScript number and
/// string escaping semantics.
pub fn canonicalize(arguments: &Value) -> String {
    let mut out = String::new();
    write_canonical(&mut out, arguments);
    out
}

// ---------------------------------------------------------------------------
// Wildcard patterns
// ---------------------------------------------------------------------------

/// Match one `*`-wildcard pattern anchored at both ends. Every character other
/// than `*` is literal (the oracle escapes all regex metacharacters). `*`
/// compiles to `.*`, and JavaScript's `.` does not match the line terminators
/// `\n`, `\r`, U+2028, or U+2029 — so neither does this matcher.
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    fn is_line_terminator(c: char) -> bool {
        matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = name.chars().collect();
    // Two-pointer glob match with star backtracking.
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            // Grow the star by one character; a star may not swallow a line terminator.
            let next_t = star_t + 1;
            if is_line_terminator(text[star_t]) {
                return false;
            }
            star = Some((star_p, next_t));
            p = star_p + 1;
            t = next_t;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

// ---------------------------------------------------------------------------
// Argument preview
// ---------------------------------------------------------------------------

/// Head-truncate the canonical arguments for quoting in the detailed reminder,
/// marking how much was omitted. Bounds only the model-visible text — the
/// chain key always uses the full canonical string.
///
/// JavaScript measures and slices strings in UTF-16 code units, so both the
/// cap comparison and the omitted count use UTF-16 lengths here. One deliberate
/// divergence: when the cap boundary falls in the middle of a surrogate pair,
/// JavaScript would emit a lone lead surrogate, which cannot exist in a Rust
/// `String`; this port ends the preview before the pair instead.
pub fn preview_arguments(canonical: &str, cap: u64) -> String {
    let cap = cap as usize;
    let total: usize = canonical.chars().map(char::len_utf16).sum();
    if total <= cap {
        return canonical.to_string();
    }
    let mut taken = String::new();
    let mut units = 0usize;
    for ch in canonical.chars() {
        if units + ch.len_utf16() > cap {
            break;
        }
        units += ch.len_utf16();
        taken.push(ch);
    }
    format!("{taken}… (+{} more chars)", total - cap)
}

// ---------------------------------------------------------------------------
// Cross-lane facades
// ---------------------------------------------------------------------------

/// Facade for `dsh-llm`'s message-source metadata. The `kind` label is
/// load-bearing: an unlabeled context would render as a user prompt in
/// derived history. `form` and `summary` mirror the `ContextFormed` metadata
/// the oracle stamps (`form: 'notice'`, `summary: '<tool> × <count>'`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSource {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Facade for `dsh-llm`'s user-message content parts. The oracle only ever
/// produces text parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ContentPart {
    Text { text: String },
}

/// Facade for `dsh-session`'s `UserMessage` as produced by `createUserMessage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserMessage {
    pub content: Vec<ContentPart>,
    pub source: MessageSource,
}

/// Facade for `dsh-tools`' `ToolExecution`. Generic over the per-agent
/// identity type `A` (the oracle keys chains on the `Agent` object identity in
/// a `WeakMap`; here the agent lane supplies any hashable instance identity).
///
/// `parent` is the nested-execution marker: nested executions neither count
/// nor reset. `arguments` is the loop's JSON parse output, or — mirroring the
/// oracle's raw-string fallback for malformed argument JSON — a
/// [`Value::String`] carrying the raw text.
#[derive(Debug, Clone)]
pub struct ToolExecution<A> {
    pub agent: Option<A>,
    pub parent: Option<u64>,
    pub name: String,
    pub arguments: Value,
}

/// Facade input for the `tools/post-execute` waterfall event. The oracle
/// listener receives `(exec, result, next)`; the Rust waterfall carries a
/// single input object, so the execution and the opaque result ride together.
/// The guard never inspects `result`.
pub struct PostExecuteEvent<A> {
    pub execution: ToolExecution<A>,
    pub result: Value,
}

/// Facade for `dsh-tools`' `PostToolDecision`. The real decision type owns
/// further fields (block/replace outcomes); the guard only ever reads and
/// extends `additional_contexts`, which rides both decision variants, so a
/// blocked call still gets the nudge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostToolDecision {
    pub additional_contexts: Vec<UserMessage>,
}

/// Facade for one message in the `agent/pre-step` input batch. Only the
/// source kind is relevant to the reset rule.
pub struct PreStepMessage {
    pub source: MessageSource,
}

// ---------------------------------------------------------------------------
// The guard
// ---------------------------------------------------------------------------

/// One agent's consecutive-repeat chain: the last tracked call's identity key
/// and its run length.
struct Chain {
    key: String,
    count: u64,
}

/**
 * The installed repeat-tool-reminder guard. Observe-and-enrich, never veto:
 * counting happens in post-execute because denied calls also flow through
 * that waterfall (`ToolRuntime.execute` routes a deny through the same
 * pipeline), and a model hammering a denied call is exactly the loop worth
 * breaking.
 *
 * Construction is fail-loud per the oracle contract: an empty `thresholds`
 * list, a non-integer, a value below 2, a duplicate, or a non-positive
 * `arguments_preview_chars` returns a [`ConfigError`] rather than falling
 * back silently.
 */
pub struct Guard<A> {
    thresholds: Vec<u64>,
    threshold_set: HashSet<u64>,
    include_patterns: Vec<String>,
    exclude_patterns: Vec<String>,
    arguments_preview_chars: u64,
    chains: Mutex<HashMap<A, Chain>>,
}

impl<A> Guard<A>
where
    A: Eq + Hash + Clone,
{
    /// Validate `config` per the fail-loud contract and install the guard's state.
    pub fn new(config: &Config) -> Result<Self, ConfigError> {
        if config.thresholds.is_empty() {
            return Err(ConfigError(
                "repeat-tool-reminder: `thresholds` must not be empty".into(),
            ));
        }
        for value in &config.thresholds {
            if value.fract() != 0.0 || !value.is_finite() || *value < 2.0 {
                return Err(ConfigError(format!(
                    "repeat-tool-reminder: invalid threshold {} — every threshold must be an integer >= 2",
                    format_js_config_number(*value),
                )));
            }
        }
        let mut threshold_set = HashSet::new();
        for value in &config.thresholds {
            if !threshold_set.insert(*value as u64) {
                return Err(ConfigError(
                    "repeat-tool-reminder: `thresholds` must not contain duplicates".into(),
                ));
            }
        }
        let mut thresholds: Vec<u64> = config.thresholds.iter().map(|v| *v as u64).collect();
        // The escalation rule reads `thresholds[0]` as the gentle tier, so
        // order is normalized here, once.
        thresholds.sort_unstable();
        if config.arguments_preview_chars.fract() != 0.0
            || !config.arguments_preview_chars.is_finite()
            || config.arguments_preview_chars < 1.0
        {
            return Err(ConfigError(format!(
                "repeat-tool-reminder: invalid argumentsPreviewChars {} — must be an integer >= 1",
                format_js_config_number(config.arguments_preview_chars),
            )));
        }
        Ok(Self {
            thresholds,
            threshold_set,
            include_patterns: config.include.clone(),
            exclude_patterns: config.exclude.clone(),
            arguments_preview_chars: config.arguments_preview_chars as u64,
            chains: Mutex::new(HashMap::new()),
        })
    }

    /// Whether a tool participates in the chain (untracked calls are
    /// transparent: they neither count nor reset). `include`/`exclude` entries
    /// are `*`-wildcard predicates over tool names at call time, not references
    /// to registry entries — a pattern matching no currently registered tool
    /// is valid.
    pub fn tracked(&self, tool_name: &str) -> bool {
        if !self.include_patterns.is_empty()
            && !self
                .include_patterns
                .iter()
                .any(|pattern| wildcard_match(pattern, tool_name))
        {
            return false;
        }
        !self
            .exclude_patterns
            .iter()
            .any(|pattern| wildcard_match(pattern, tool_name))
    }

    /**
     * Advance the calling agent's chain for one model-direct attempt and return
     * the reminder at a configured threshold. Nested executions neither count
     * nor reset.
     */
    pub fn observe(&self, exec: &ToolExecution<A>) -> Option<UserMessage> {
        let agent = exec.agent.clone()?;
        if exec.parent.is_some() {
            return None;
        }
        if !self.tracked(&exec.name) {
            return None;
        }
        let canonical = canonicalize(&exec.arguments);
        // The chain key is `JSON.stringify([name, canonical])`.
        let mut key = String::from("[");
        write_json_string(&mut key, &exec.name);
        key.push(',');
        write_json_string(&mut key, &canonical);
        key.push(']');
        let count = {
            let mut chains = self.chains.lock().expect("chains poisoned");
            let count = match chains.get(&agent) {
                Some(chain) if chain.key == key => chain.count + 1,
                _ => 1,
            };
            chains.insert(agent, Chain { key, count });
            count
        };
        if !self.threshold_set.contains(&count) {
            return None;
        }
        let text = if count == self.thresholds[0] {
            GENTLE_REMINDER.to_string()
        } else {
            detailed_reminder(
                &exec.name,
                count,
                &preview_arguments(&canonical, self.arguments_preview_chars),
            )
        };
        Some(UserMessage {
            content: vec![ContentPart::Text { text }],
            source: MessageSource {
                kind: "repeat-tool-reminder".into(),
                form: Some("notice".into()),
                summary: Some(format!("{} × {}", exec.name, count)),
            },
        })
    }

    /// Prepend the guard's reminder ahead of every downstream context while
    /// preserving each downstream context's source and metadata.
    pub fn enrich_decision(
        &self,
        reminder: Option<UserMessage>,
        mut downstream: PostToolDecision,
    ) -> PostToolDecision {
        if let Some(reminder) = reminder {
            let mut contexts = Vec::with_capacity(downstream.additional_contexts.len() + 1);
            contexts.push(reminder);
            contexts.append(&mut downstream.additional_contexts);
            downstream.additional_contexts = contexts;
        }
        downstream
    }

    /**
     * The `agent/pre-step` reset hook. A user interjection changes the context;
     * repetition across it is not a loop. Pure reset: the oracle always
     * delegates, attaching nothing and vetoing nothing, so this method only
     * reports nothing back — callers wire delegation.
     */
    pub fn observe_pre_step(&self, agent: &A, messages: &[PreStepMessage]) {
        if messages.iter().any(|message| message.source.kind == "user") {
            self.chains.lock().expect("chains poisoned").remove(agent);
        }
    }
}

/// Render a config number inside error messages the way JavaScript template
/// interpolation would (integers without a trailing `.0`).
fn format_js_config_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        let mut out = String::new();
        write_js_f64(&mut out, value);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn exec<A: Clone>(agent: Option<A>, name: &str, arguments: Value) -> ToolExecution<A> {
        ToolExecution {
            agent,
            parent: None,
            name: name.into(),
            arguments,
        }
    }

    #[test]
    fn canonicalize_sorts_keys_deeply() {
        let a = json!({"b": 1, "a": {"y": [1, {"q": 2, "p": 3}], "x": true}});
        let b = json!({"a": {"x": true, "y": [1, {"p": 3, "q": 2}]}, "b": 1});
        assert_eq!(canonicalize(&a), canonicalize(&b));
        assert_eq!(
            canonicalize(&a),
            r#"{"a":{"x":true,"y":[1,{"p":3,"q":2}]},"b":1}"#
        );
    }

    #[test]
    fn canonicalize_formats_numbers_like_javascript() {
        assert_eq!(canonicalize(&json!(1.0)), "1");
        assert_eq!(canonicalize(&json!(0.000001)), "0.000001");
        assert_eq!(canonicalize(&json!(1e-7)), "1e-7");
        assert_eq!(canonicalize(&json!(1e21)), "1e+21");
        assert_eq!(canonicalize(&json!(1e20)), "100000000000000000000");
        assert_eq!(canonicalize(&json!(1.5)), "1.5");
        assert_eq!(canonicalize(&json!(-0.0)), "0");
        assert_eq!(canonicalize(&json!(42)), "42");
        assert_eq!(canonicalize(&json!(-7)), "-7");
        assert_eq!(canonicalize(&json!(0.0000012)), "0.0000012");
        assert_eq!(
            canonicalize(&json!(123456789012345680000.0)),
            "123456789012345680000"
        );
    }

    #[test]
    fn canonicalize_escapes_strings_like_javascript() {
        assert_eq!(
            canonicalize(&json!("a\"b\\c\nd\te\u{8}\u{c}\r")),
            r#""a\"b\\c\nd\te\b\f\r""#
        );
        assert_eq!(canonicalize(&json!("\u{1}")), r#""\u0001""#);
        assert_eq!(canonicalize(&json!("héllo")), r#""héllo""#);
    }

    #[test]
    fn wildcard_match_is_anchored_and_literal() {
        assert!(wildcard_match("mcp_*", "mcp_read"));
        assert!(!wildcard_match("mcp_*", "other"));
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("a*c", "abc"));
        assert!(wildcard_match("a.c", "a.c"));
        assert!(!wildcard_match("a.c", "abc"));
        assert!(!wildcard_match("ab", "abc"));
        assert!(wildcard_match("a**c", "abc"));
        // `.` semantics: star does not swallow line terminators.
        assert!(!wildcard_match("a*c", "a\nc"));
        assert!(!wildcard_match("a*c", "a\u{2028}c"));
    }

    #[test]
    fn preview_truncates_with_utf16_accounting() {
        let text = "x".repeat(600);
        let preview = preview_arguments(&text, 500);
        assert!(preview.starts_with(&"x".repeat(500)));
        assert!(preview.ends_with("… (+100 more chars)"));
        assert_eq!(preview_arguments("short", 500), "short");
        // Astral characters count as two UTF-16 units.
        let astral = "😀".repeat(300);
        let preview = preview_arguments(&astral, 500);
        assert_eq!(preview, format!("{}… (+100 more chars)", "😀".repeat(250)));
    }

    #[test]
    fn config_validation_is_fail_loud() {
        let empty = Config {
            thresholds: vec![],
            ..Default::default()
        };
        assert_eq!(
            Guard::<u64>::new(&empty).err().unwrap().0,
            "repeat-tool-reminder: `thresholds` must not be empty"
        );
        let low = Config {
            thresholds: vec![1.0],
            ..Default::default()
        };
        assert_eq!(
            Guard::<u64>::new(&low).err().unwrap().0,
            "repeat-tool-reminder: invalid threshold 1 — every threshold must be an integer >= 2"
        );
        let fractional = Config {
            thresholds: vec![2.5],
            ..Default::default()
        };
        assert_eq!(
            Guard::<u64>::new(&fractional).err().unwrap().0,
            "repeat-tool-reminder: invalid threshold 2.5 — every threshold must be an integer >= 2"
        );
        let duplicate = Config {
            thresholds: vec![3.0, 3.0],
            ..Default::default()
        };
        assert_eq!(
            Guard::<u64>::new(&duplicate).err().unwrap().0,
            "repeat-tool-reminder: `thresholds` must not contain duplicates"
        );
        let bad_preview = Config {
            arguments_preview_chars: 0.0,
            ..Default::default()
        };
        assert_eq!(
            Guard::<u64>::new(&bad_preview).err().unwrap().0,
            "repeat-tool-reminder: invalid argumentsPreviewChars 0 — must be an integer >= 1"
        );
    }

    #[test]
    fn gentle_then_detailed_escalation() {
        let guard = Guard::new(&Config::default()).unwrap();
        let call = || exec(Some(1u64), "read", json!({"path": "/tmp/x"}));
        assert!(guard.observe(&call()).is_none());
        assert!(guard.observe(&call()).is_none());
        let third = guard
            .observe(&call())
            .expect("third repeat hits threshold 3");
        let ContentPart::Text { text } = &third.content[0];
        assert_eq!(text, GENTLE_REMINDER);
        assert_eq!(third.source.kind, "repeat-tool-reminder");
        assert_eq!(third.source.form.as_deref(), Some("notice"));
        assert_eq!(third.source.summary.as_deref(), Some("read × 3"));
        assert!(guard.observe(&call()).is_none());
        let fifth = guard
            .observe(&call())
            .expect("fifth repeat hits threshold 5");
        let ContentPart::Text { text } = &fifth.content[0];
        let expected = detailed_reminder("read", 5, r#"{"path":"/tmp/x"}"#);
        assert_eq!(text, &expected);
        assert!(text.contains("- tool: read\n"));
        assert!(text.contains("- consecutive_calls: 5\n"));
    }

    #[test]
    fn different_arguments_or_tools_reset_the_chain() {
        let guard = Guard::new(&Config::default()).unwrap();
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({"a": 1})))
                .is_none()
        );
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({"a": 1})))
                .is_none()
        );
        // A different call resets the run.
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({"a": 2})))
                .is_none()
        );
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({"a": 1})))
                .is_none()
        );
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({"a": 1})))
                .is_none()
        );
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({"a": 1})))
                .is_some()
        );
    }

    #[test]
    fn agents_have_independent_chains() {
        let guard = Guard::new(&Config::default()).unwrap();
        for _ in 0..2 {
            guard.observe(&exec(Some(1u64), "read", json!({})));
            guard.observe(&exec(Some(2u64), "read", json!({})));
        }
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({})))
                .is_some()
        );
        assert!(
            guard
                .observe(&exec(Some(2u64), "read", json!({})))
                .is_some()
        );
    }

    #[test]
    fn nested_and_agentless_executions_are_transparent() {
        let guard = Guard::new(&Config::default()).unwrap();
        let mut nested = exec(Some(1u64), "read", json!({}));
        nested.parent = Some(7);
        assert!(guard.observe(&nested).is_none());
        let agentless = exec(None::<u64>, "read", json!({}));
        assert!(guard.observe(&agentless).is_none());
        // Neither disturbed the chain: two direct calls then the third reminds.
        guard.observe(&exec(Some(1u64), "read", json!({})));
        guard.observe(&exec(Some(1u64), "read", json!({})));
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({})))
                .is_some()
        );
    }

    #[test]
    fn include_exclude_patterns_gate_tracking() {
        let config = Config {
            include: vec!["mcp_*".into()],
            exclude: vec!["mcp_safe".into()],
            ..Default::default()
        };
        let guard = Guard::new(&config).unwrap();
        assert!(guard.tracked("mcp_read"));
        assert!(!guard.tracked("mcp_safe"));
        assert!(!guard.tracked("read"));
        // Untracked calls are transparent: they neither count nor reset.
        for _ in 0..2 {
            guard.observe(&exec(Some(1u64), "mcp_read", json!({})));
        }
        guard.observe(&exec(Some(1u64), "read", json!({})));
        assert!(
            guard
                .observe(&exec(Some(1u64), "mcp_read", json!({})))
                .is_some()
        );
    }

    #[test]
    fn user_interjection_resets_the_chain() {
        let guard = Guard::new(&Config::default()).unwrap();
        for _ in 0..2 {
            guard.observe(&exec(Some(1u64), "read", json!({})));
        }
        let user = PreStepMessage {
            source: MessageSource {
                kind: "user".into(),
                form: None,
                summary: None,
            },
        };
        guard.observe_pre_step(&1u64, &[user]);
        // Chain restarted: the next two calls stay silent.
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({})))
                .is_none()
        );
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({})))
                .is_none()
        );
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({})))
                .is_some()
        );
    }

    #[test]
    fn non_user_interjection_preserves_the_chain() {
        let guard = Guard::new(&Config::default()).unwrap();
        for _ in 0..2 {
            guard.observe(&exec(Some(1u64), "read", json!({})));
        }
        let notice = PreStepMessage {
            source: MessageSource {
                kind: "repeat-tool-reminder".into(),
                form: None,
                summary: None,
            },
        };
        guard.observe_pre_step(&1u64, &[notice]);
        assert!(
            guard
                .observe(&exec(Some(1u64), "read", json!({})))
                .is_some()
        );
    }

    #[test]
    fn enrich_prepends_ahead_of_downstream_contexts() {
        let guard = Guard::new(&Config::default()).unwrap();
        let reminder = guard
            .observe(&exec(Some(1u64), "read", json!({})))
            .unwrap_or_else(|| UserMessage {
                content: vec![ContentPart::Text {
                    text: "synthetic".into(),
                }],
                source: MessageSource {
                    kind: "repeat-tool-reminder".into(),
                    form: Some("notice".into()),
                    summary: None,
                },
            });
        let theirs = UserMessage {
            content: vec![ContentPart::Text {
                text: "downstream".into(),
            }],
            source: MessageSource {
                kind: "other-guard".into(),
                form: None,
                summary: None,
            },
        };
        let downstream = PostToolDecision {
            additional_contexts: vec![theirs],
        };
        let merged = guard.enrich_decision(Some(reminder), downstream);
        assert_eq!(merged.additional_contexts.len(), 2);
        assert_eq!(
            merged.additional_contexts[0].source.kind,
            "repeat-tool-reminder"
        );
        assert_eq!(merged.additional_contexts[1].source.kind, "other-guard");
        // No reminder: the downstream decision passes through untouched.
        let untouched = guard.enrich_decision(None, merged.clone());
        assert_eq!(untouched, merged);
    }

    #[test]
    fn custom_first_threshold_keeps_escalation_order() {
        let config = Config {
            thresholds: vec![5.0, 2.0],
            ..Default::default()
        };
        let guard = Guard::new(&config).unwrap();
        let call = || exec(Some(1u64), "read", json!({}));
        guard.observe(&call());
        // Sorted ascending: 2 is the gentle tier even though it was listed second.
        let second = guard.observe(&call()).expect("threshold 2 fires");
        let ContentPart::Text { text } = &second.content[0];
        assert_eq!(text, GENTLE_REMINDER);
        guard.observe(&call());
        guard.observe(&call());
        let fifth = guard.observe(&call()).expect("threshold 5 fires");
        let ContentPart::Text { text } = &fifth.content[0];
        assert!(text.starts_with("Repeated tool call detected:"));
    }

    #[test]
    fn arguments_preview_cap_bounds_only_the_reminder() {
        let config = Config {
            arguments_preview_chars: 10.0,
            thresholds: vec![2.0, 3.0],
            ..Default::default()
        };
        let guard = Guard::new(&config).unwrap();
        let long = json!({"body": "x".repeat(100)});
        guard.observe(&exec(Some(1u64), "write", long.clone()));
        guard.observe(&exec(Some(1u64), "write", long.clone()));
        let reminder = guard
            .observe(&exec(Some(1u64), "write", long))
            .expect("threshold 3");
        let ContentPart::Text { text } = &reminder.content[0];
        let canonical = canonicalize(&json!({"body": "x".repeat(100)}));
        let expected_preview = preview_arguments(&canonical, 10);
        assert!(text.contains(&format!("- arguments: {expected_preview}\n")));
        assert!(text.contains("more chars"));
    }
}
