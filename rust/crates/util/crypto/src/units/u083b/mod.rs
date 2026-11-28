//! UUID minting and canonical base64 helpers.

use dsh_prelude::uuid::Uuid;

/// RFC 9562 UUID string.
pub type UuidString = String;

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode bytes as canonical padded base64.
pub fn bytes_to_base64(data: &[u8]) -> String {
    let mut output = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(BASE64[(first >> 2) as usize] as char);
        output.push(BASE64[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        if chunk.len() > 1 {
            output.push(BASE64[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(BASE64[(third & 0x3f) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

/// Random RFC 9562 version-4 UUID string.
pub fn random_uuid() -> UuidString {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_canonical() {
        assert_eq!(bytes_to_base64(b""), "");
        assert_eq!(bytes_to_base64(b"f"), "Zg==");
        assert_eq!(bytes_to_base64(b"fo"), "Zm8=");
        assert_eq!(bytes_to_base64(b"foo"), "Zm9v");
        assert_eq!(bytes_to_base64(b"hello world"), "aGVsbG8gd29ybGQ=");
    }

    #[test]
    fn uuid_shape_and_bits_match_rfc9562() {
        let value = random_uuid();
        assert_eq!(value.len(), 36);
        assert_eq!(value.as_bytes()[14], b'4');
        assert!(matches!(value.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }
}
