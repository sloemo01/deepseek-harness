//! Runtime binary, clone, and equality helpers.

use dsh_prelude::serde_json::Value;
use std::collections::BTreeSet;

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Binary conversion helpers corresponding to the `Binary` namespace.
pub mod binary {
    use super::BASE64;

    /// Encode binary data as base64.
    pub fn to_base64(source: &[u8]) -> String {
        let mut output = String::with_capacity(source.len().div_ceil(3) * 4);
        for chunk in source.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let bits = (b0 << 16) | (b1 << 8) | b2;
            output.push(BASE64[(bits >> 18) as usize & 63] as char);
            output.push(BASE64[(bits >> 12) as usize & 63] as char);
            output.push(if chunk.len() > 1 {
                BASE64[(bits >> 6) as usize & 63] as char
            } else {
                '='
            });
            output.push(if chunk.len() > 2 {
                BASE64[bits as usize & 63] as char
            } else {
                '='
            });
        }
        output
    }

    fn decode_char(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some((byte - b'A') as u32),
            b'a'..=b'z' => Some((byte - b'a' + 26) as u32),
            b'0'..=b'9' => Some((byte - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    /// Decode a base64 string into binary data. Whitespace and foreign
    /// characters are ignored, matching Node's permissive `Buffer.from` form.
    pub fn from_base64(source: &str) -> Vec<u8> {
        let mut clean = Vec::new();
        for byte in source.bytes() {
            if byte == b'=' || decode_char(byte).is_some() {
                clean.push(byte);
            }
        }
        let mut output = Vec::with_capacity(clean.len() / 4 * 3);
        for chunk in clean.chunks(4) {
            if chunk.len() < 2 {
                break;
            }
            let mut vals = [0_u32; 4];
            let mut padding = 0;
            for (index, slot) in vals.iter_mut().enumerate() {
                match chunk.get(index) {
                    Some(b'=') => {
                        padding += 1;
                        *slot = 0;
                    }
                    Some(byte) => *slot = decode_char(*byte).unwrap_or(0),
                    None => {
                        padding += 1;
                        *slot = 0;
                    }
                }
            }
            let bits = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
            output.push((bits >> 16) as u8);
            if padding < 2 && chunk.len() > 2 {
                output.push((bits >> 8) as u8);
            }
            if padding < 1 && chunk.len() > 3 {
                output.push(bits as u8);
            }
        }
        output
    }

    /// Encode binary data as lowercase hexadecimal.
    pub fn to_hex(source: &[u8]) -> String {
        source.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Decode hexadecimal like the JavaScript implementation: an odd trailing
    /// nibble is dropped and malformed pairs become zero bytes.
    pub fn from_hex(source: &str) -> Vec<u8> {
        let hex = if source.len() % 2 == 0 {
            source
        } else {
            &source[..source.len().saturating_sub(1)]
        };
        hex.as_bytes()
            .chunks(2)
            .map(|pair| {
                let text = std::str::from_utf8(pair).unwrap_or("");
                u8::from_str_radix(text, 16).unwrap_or(0)
            })
            .collect()
    }
}

/// Decode a base64 string into binary data.
pub fn base64_to_array_buffer(source: &str) -> Vec<u8> {
    binary::from_base64(source)
}

/// Encode binary data as base64.
pub fn array_buffer_to_base64(source: &[u8]) -> String {
    binary::to_base64(source)
}

/// Decode a hex string into binary data.
pub fn hex_to_array_buffer(source: &str) -> Vec<u8> {
    binary::from_hex(source)
}

/// Encode binary data as hex.
pub fn array_buffer_to_hex(source: &[u8]) -> String {
    binary::to_hex(source)
}

/// Deep-clone JSON data. Rust values are immutable, so `Clone` already has the
/// detached-input semantics of the JavaScript helper.
pub fn clone(source: &Value) -> Value {
    source.clone()
}

fn number_eq(a: &dsh_prelude::serde_json::Number, b: &dsh_prelude::serde_json::Number) -> bool {
    if let (Some(a), Some(b)) = (a.as_f64(), b.as_f64()) {
        a == b
    } else {
        a == b
    }
}

/// Compare JSON values recursively. Object keys are compared as the union of
/// keys on both sides, so a missing key only equals an explicit null in the
/// non-strict mode (the closest representable analogue of JS `undefined`).
pub fn deep_equal(a: &Value, b: &Value, strict: bool) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => number_eq(a, b),
        (Value::Null, Value::Null) => !strict,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| deep_equal(a, b, strict))
        }
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
            keys.into_iter().all(|key| {
                match (a.get(key), b.get(key)) {
                    (Some(av), Some(bv)) => deep_equal(av, bv, strict),
                    (Some(Value::Null), None) | (None, Some(Value::Null)) => !strict,
                    (None, None) => true,
                    _ => false,
                }
            })
        }
        _ => false,
    }
}

/// Compare binary buffers byte for byte.
pub fn binary_equal(a: &[u8], b: &[u8]) -> bool {
    a == b
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn binary_codecs_round_trip() {
        assert_eq!(binary::to_base64(b"hello"), "aGVsbG8=");
        assert_eq!(binary::from_base64("aGVsbG8="), b"hello");
        assert_eq!(binary::to_hex(&[0, 15, 255]), "000fff");
        assert_eq!(binary::from_hex("000fff"), vec![0, 15, 255]);
        assert_eq!(binary::from_hex("abc"), vec![0xab]);
    }

    #[test]
    fn deep_equal_uses_union_keys() {
        assert!(deep_equal(&json!({"a": 1}), &json!({"a": 1.0}), true));
        assert!(!deep_equal(&json!({"a": 1}), &json!({"a": 1, "b": 2}), true));
        assert!(deep_equal(&json!({"a": null}), &json!({}), false));
        assert!(!deep_equal(&json!({"a": null}), &json!({}), true));
    }
}
