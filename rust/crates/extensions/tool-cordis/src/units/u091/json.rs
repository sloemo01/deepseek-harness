//! JavaScript-faithful JSON text for model-facing rendering.
//!
//! The oracle renders tool output with `JSON.stringify(value, null, 2)`.
//! `serde_json::to_string_pretty` matches that layout exactly except for
//! number formatting, so this module walks the value and renders numbers with
//! ECMA-262 `Number.prototype.toString` semantics. The `js_double` algorithm
//! mirrors `dsh-api-gateway`'s `json.rs`; the two must stay in sync until a
//! shared util lane owns JavaScript-compatible JSON text.

use serde_json::{Number, Value};

/// The exact text `JSON.stringify(value, null, 2)` produces for a lossless
/// JSON value.
pub fn to_js_json_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_pretty(value, &mut out, 0);
    out
}

fn write_indent(out: &mut String, depth: usize) {
    out.extend(std::iter::repeat_n(' ', depth * 2));
}

fn write_pretty(value: &Value, out: &mut String, depth: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&js_number(number)),
        Value::String(text) => {
            // `serde_json` escapes exactly the set `JSON.stringify` escapes.
            out.push_str(&serde_json::to_string(text).expect("string serialization is infallible"));
        }
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push('\n');
                write_indent(out, depth + 1);
                write_pretty(item, out, depth + 1);
            }
            out.push('\n');
            write_indent(out, depth);
            out.push(']');
        }
        Value::Object(fields) => {
            if fields.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (index, (key, item)) in fields.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push('\n');
                write_indent(out, depth + 1);
                out.push_str(
                    &serde_json::to_string(key).expect("string serialization is infallible"),
                );
                out.push_str(": ");
                write_pretty(item, out, depth + 1);
            }
            out.push('\n');
            write_indent(out, depth);
            out.push('}');
        }
    }
}

/// Number text as JavaScript renders the IEEE-754 double that `JSON.parse`
/// would produce for this number.
fn js_number(number: &Number) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pretty_print_matches_json_stringify_oracle() {
        // Captured from Node.js `JSON.stringify(value, null, 2)` for the same value.
        let value = serde_json::json!({
            "a": 1e300, "b": 0.0000001, "c": [1, {"d": 0.5}], "e": [], "f": {},
            "g": -0.0, "h": 1e21, "i": 1e20, "j": 1.2345678901234568e20,
            "k": "x\u{1}y", "l": 2.5e-7,
        });
        let expected = "{\n  \"a\": 1e+300,\n  \"b\": 1e-7,\n  \"c\": [\n    1,\n    {\n      \"d\": 0.5\n    }\n  ],\n  \"e\": [],\n  \"f\": {},\n  \"g\": 0,\n  \"h\": 1e+21,\n  \"i\": 100000000000000000000,\n  \"j\": 123456789012345680000,\n  \"k\": \"x\\u0001y\",\n  \"l\": 2.5e-7\n}";
        assert_eq!(to_js_json_pretty(&value), expected);
    }

    #[test]
    fn simple_values_match() {
        assert_eq!(
            to_js_json_pretty(&serde_json::json!({"providers": []})),
            "{\n  \"providers\": []\n}"
        );
        assert_eq!(to_js_json_pretty(&serde_json::json!(42)), "42");
        assert_eq!(to_js_json_pretty(&serde_json::json!(null)), "null");
    }
}
