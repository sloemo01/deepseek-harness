//! Rust port of `packages/util/crypto` (unit `u083b`).
//!
//! UUID minting and canonical base64 encoding. The TypeScript original exists
//! because `crypto.randomUUID` is a secure-context Web API; in Rust the `uuid`
//! crate supplies the same RFC 9562 v4 shape directly.

use dsh_prelude::uuid;

/// RFC 9562 UUID string, the shape `crypto.randomUUID` declares.
pub type Uuid = String;

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode bytes as canonical base64 (with padding), matching `btoa` output.
pub fn bytes_to_base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64_ALPHABET[(n >> 18) as usize & 0x3f] as char);
        out.push(BASE64_ALPHABET[(n >> 12) as usize & 0x3f] as char);
        out.push(if chunk.len() > 1 {
            BASE64_ALPHABET[(n >> 6) as usize & 0x3f] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            BASE64_ALPHABET[n as usize & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

/// Random v4 UUID, minted from OS randomness with the RFC 9562 §5.4 version
/// and variant bits pinned exactly as the TypeScript implementation pins them.
pub fn random_uuid() -> Uuid {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_canonical_encoding() {
        assert_eq!(bytes_to_base64(b""), "");
        assert_eq!(bytes_to_base64(b"f"), "Zg==");
        assert_eq!(bytes_to_base64(b"fo"), "Zm8=");
        assert_eq!(bytes_to_base64(b"foo"), "Zm9v");
        assert_eq!(bytes_to_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(bytes_to_base64(&[0xff, 0xee, 0xdd]), "/+7d");
    }

    #[test]
    fn uuid_has_v4_shape() {
        let id = random_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(id.chars().filter(|c| *c == '-').count(), 4);
        assert_eq!(id.as_bytes()[14], b'4');
        assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn uuids_are_unique() {
        assert_ne!(random_uuid(), random_uuid());
    }
}
