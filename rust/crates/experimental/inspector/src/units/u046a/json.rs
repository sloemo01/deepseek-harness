//! Lossless JSON helpers for Inspector transports.

use dsh_prelude::serde_json::{self, Value};

/// Number of UTF-8 bytes in the canonical JSON representation used for transport limits.
pub fn json_byte_length(value: &Value) -> usize {
    serde_json::to_vec(value)
        .expect("serde_json values are always serializable")
        .len()
}

/// Number of UTF-8 bytes in any serializable protocol frame.
pub fn serializable_byte_length<T: dsh_prelude::serde::Serialize>(value: &T) -> usize {
    serde_json::to_vec(value)
        .expect("validated protocol frames must serialize")
        .len()
}

/// Serialize with the compact representation used by Inspector byte accounting.
pub fn encode_json(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("serde_json values are always serializable")
}

/// Parse a JSON byte or text frame.
pub fn decode_json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| format!("inspector protocol: invalid JSON: {error}"))
}
