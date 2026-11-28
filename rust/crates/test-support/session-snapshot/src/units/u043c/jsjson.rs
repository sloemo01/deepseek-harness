//! JavaScript-compatible JSON text: the exact output `JSON.stringify` produces
//! for the same value, compact and two-space-indented forms.
//!
//! Session fixtures are byte-compared against text the TypeScript harness
//! wrote with `JSON.stringify`, so number formatting, key order, and
//! whitespace must match exactly. Mirrors the established port pattern in
//! `crates/api/gateway/src/json.rs` (a cross-lane owner); duplicated locally
//! because test-support must not depend on the API gateway crate.

use serde_json::{Number, Value};

/// Serialize a value as `JSON.stringify` does: compact, insertion-ordered
/// keys, and JavaScript number formatting.
pub fn to_js_json(value: &Value) -> String {
    let mut out = String::new();
    write_js_json(value, &mut out);
    out
}

/// Append the compact `JSON.stringify` text of `value` to `out`.
pub fn write_js_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&js_number(number)),
        Value::String(text) => write_js_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_js_json(item, out);
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            for (index, (key, item)) in fields.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_js_string(key, out);
                out.push(':');
                write_js_json(item, out);
            }
            out.push('}');
        }
    }
}

/// Serialize a value as `JSON.stringify(value, null, 2)` does: two-space
/// indent, empty containers collapsed, insertion-ordered keys.
pub fn to_js_json_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_js_json_pretty(value, &mut out, 0);
    out
}

fn write_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_js_json_pretty(value: &Value, out: &mut String, level: usize) {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                write_indent(out, level + 1);
                write_js_json_pretty(item, out, level + 1);
                if index + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            write_indent(out, level);
            out.push(']');
        }
        Value::Object(fields) => {
            if fields.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (index, (key, item)) in fields.iter().enumerate() {
                write_indent(out, level + 1);
                write_js_string(key, out);
                out.push_str(": ");
                write_js_json_pretty(item, out, level + 1);
                if index + 1 < fields.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            write_indent(out, level);
            out.push('}');
        }
        scalar => write_js_json(scalar, out),
    }
}

/// Append one JSON string literal; `serde_json` escapes the same set as `JSON.stringify`.
pub fn write_js_string(text: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(text).expect("string serialization is infallible"));
}

/// Number text as JavaScript's `Number.prototype.toString` renders the
/// IEEE-754 double that `JSON.parse` would produce for this number.
pub fn js_number(number: &Number) -> String {
    const SAFE: u64 = 1 << 53;
    if let Some(value) = number.as_u64().filter(|value| *value <= SAFE) {
        return value.to_string();
    }
    if let Some(value) = number.as_i64().filter(|value| value.unsigned_abs() <= SAFE) {
        return value.to_string();
    }
    js_double(number.as_f64().unwrap_or(f64::NAN))
}

fn js_double(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    // Rust's exponent formatting yields the shortest round-tripping digits.
    let formatted = format!("{:e}", value.abs());
    let (mantissa, exponent) = formatted
        .split_once('e')
        .expect("exponent formatting always contains 'e'");
    let exponent: i32 = exponent.parse().expect("exponent is an integer");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exponent + 1;
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n > 0 { '+' } else { '-' });
        out.push_str(&(n - 1).abs().to_string());
    }
    out
}

/// Parse JSON text, panicking like `JSON.parse` throws when invalid.
///
/// These are test-support utilities: invalid input is a test failure either
/// way, so the panic carries the parse error verbatim.
pub fn parse_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("invalid JSON: {error}: {text:.120}"))
}

/// Parse one JSONL text into its records, skipping blank lines, panicking on
/// invalid JSON exactly where `JSON.parse` would throw in the TypeScript oracle.
pub fn parse_jsonl_records(text: &str) -> Vec<Value> {
    text.split('\n')
        .filter(|line| !line.trim().is_empty())
        .map(parse_json)
        .collect()
}

/// Whether a parsed JSON value is a non-array object (`isRecord` in the oracle).
pub fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// JavaScript `Number.isSafeInteger`.
pub fn is_safe_integer(value: f64) -> bool {
    value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_matches_json_stringify() {
        let parsed: Value = serde_json::from_str(r#"{"z":1,"a":[1.5,"x",null],"n":1e21}"#).unwrap();
        assert_eq!(
            to_js_json(&parsed),
            r#"{"z":1,"a":[1.5,"x",null],"n":1e+21}"#
        );
    }

    #[test]
    fn pretty_matches_two_space_stringify() {
        let parsed: Value =
            serde_json::from_str(r#"{"initial":[1],"changes":[],"empty":{}}"#).unwrap();
        assert_eq!(
            to_js_json_pretty(&parsed),
            "{\n  \"initial\": [\n    1\n  ],\n  \"changes\": [],\n  \"empty\": {}\n}"
        );
    }
}
