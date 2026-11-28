//! Lossless JSON checks and JavaScript-compatible JSON text.
//!
//! Every Remote carrier exchanges JSON produced or consumed by
//! `JSON.stringify`/`JSON.parse`. [`is_remote_json_value`] mirrors the
//! TypeScript `isRemoteJsonValue` boundary check, and [`to_js_json`] writes the
//! exact text `JSON.stringify` would emit for the same value, so byte budgets,
//! frame overhead, and recorded fixtures agree across both runtimes.

use serde_json::{Map, Number, Value};

/// Whether a value crosses JSON transport without coercion or omission.
///
/// `serde_json` cannot hold `NaN`, infinities, or non-string keys, so the only
/// lossy value left is negative zero, which JavaScript serializes as `0`.
pub fn is_remote_json_value(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => true,
        Value::Number(number) => !is_negative_zero(number),
        Value::Array(items) => items.iter().all(is_remote_json_value),
        Value::Object(fields) => fields.values().all(is_remote_json_value),
    }
}

/// Whether a value may travel as one uplink item: absent (an `item` frame
/// without `value`) or a lossless JSON value.
pub fn is_remote_uplink_item(value: Option<&Value>) -> bool {
    value.is_none_or(is_remote_json_value)
}

/// Whether a JSON object has exactly the given keys.
pub fn exact_keys(fields: &Map<String, Value>, expected: &[&str]) -> bool {
    fields.len() == expected.len() && expected.iter().all(|key| fields.contains_key(*key))
}

/// Whether a JSON object has every required key and no key outside `required` and `optional`.
pub fn only_keys(fields: &Map<String, Value>, required: &[&str], optional: &[&str]) -> bool {
    required.iter().all(|key| fields.contains_key(*key))
        && fields
            .keys()
            .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
}

/// Serialize a value as `JSON.stringify` does: compact, insertion-ordered
/// keys, and JavaScript number formatting.
pub fn to_js_json(value: &Value) -> String {
    let mut out = String::new();
    write_js_json(value, &mut out);
    out
}

/// Append the `JSON.stringify` text of `value` to `out`.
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

fn is_negative_zero(number: &Number) -> bool {
    number
        .as_f64()
        .is_some_and(|value| value == 0.0 && value.is_sign_negative())
        && !number.is_i64()
        && !number.is_u64()
}

/// JavaScript `String.prototype.length`: UTF-16 code units.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_match_json_stringify() {
        let parsed: Value =
            serde_json::from_str("[1.0,1e21,1e-7,0.1,123456789012345680000,1.5e300,9007199254740994,-2.5,100,1e-6,123.456]")
                .unwrap();
        assert_eq!(
            to_js_json(&parsed),
            "[1,1e+21,1e-7,0.1,123456789012345680000,1.5e+300,9007199254740994,-2.5,100,0.000001,123.456]"
        );
    }

    #[test]
    fn negative_zero_is_lossy() {
        let parsed: Value = serde_json::from_str("-0.0").unwrap();
        assert!(!is_remote_json_value(&parsed));
        assert_eq!(to_js_json(&parsed), "0");
        assert!(is_remote_json_value(&json!({"a": [0, 1.5, "x", null]})));
    }

    #[test]
    fn objects_keep_insertion_order() {
        let parsed: Value =
            serde_json::from_str(r#"{"z":1,"a":{"y":"\u001f\n","b":true}}"#).unwrap();
        assert_eq!(
            to_js_json(&parsed),
            r#"{"z":1,"a":{"y":"\u001f\n","b":true}}"#
        );
    }
}
