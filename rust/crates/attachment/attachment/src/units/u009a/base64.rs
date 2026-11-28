//! Canonical base64 used by wire upload admission.
//!
//! The remote protocol rejects padding/alphabet variants instead of accepting
//! several spellings of the same bytes. This implementation is intentionally
//! small and dependency-free; canonicality is checked by round-tripping.

use super::error::AttachmentError;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn value(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some(u32::from(byte - b'A')),
        b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decode base64, accepting either canonical or non-canonical spelling here.
/// Callers decide canonicality by comparing `encode(decode(input)) == input`,
/// matching Node's `Buffer.from(..., 'base64')` round-trip behavior.
pub fn decode(data: &str) -> Result<Vec<u8>, ()> {
    if data.len() % 4 != 0 {
        return Err(());
    }
    let bytes = data.as_bytes();
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    for (chunk_index, chunk) in bytes.chunks(4).enumerate() {
        let last_chunk = chunk_index + 1 == bytes.len() / 4;
        let pad = if last_chunk {
            chunk.iter().rev().take_while(|byte| **byte == b'=').count()
        } else {
            0
        };
        if pad > 2 || chunk[..4 - pad].iter().any(|byte| *byte == b'=') {
            return Err(());
        }
        let mut n = 0u32;
        for (position, byte) in chunk.iter().enumerate() {
            if position >= 4 - pad {
                if *byte != b'=' {
                    return Err(());
                }
            } else {
                n = (n << 6) | value(*byte).ok_or(())?;
            }
        }
        out.push((n >> 10) as u8);
        if pad < 2 {
            out.push((n >> 2) as u8);
        }
        if pad < 1 {
            out.push((n << 6) as u8);
        }
    }
    Ok(out)
}

pub fn decode_canonical(
    data: &str,
    empty_accepted: bool,
    code: &'static str,
) -> Result<Vec<u8>, AttachmentError> {
    let decoded = decode(data).map_err(|()| {
        AttachmentError::new(
            if code == "INVALID_IMAGE_BASE64" {
                "Image upload is not canonical base64."
            } else {
                "File upload is not canonical base64."
            },
            code,
        )
    })?;
    if (data.is_empty() && !empty_accepted) || encode(&decoded) != data {
        return Err(AttachmentError::new(
            if code == "INVALID_IMAGE_BASE64" {
                "Image upload is not canonical base64."
            } else {
                "File upload is not canonical base64."
            },
            code,
        ));
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_round_trip() {
        assert_eq!(encode(b""), "");
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foo"), "Zm9v");
        assert_eq!(decode("Zm9v"), Ok(b"foo".to_vec()));
        assert!(decode_canonical("Zm9v", false, "INVALID_IMAGE_BASE64").is_ok());
        assert!(decode_canonical("Zm9v\n", false, "INVALID_IMAGE_BASE64").is_err());
        assert!(decode_canonical("", false, "INVALID_IMAGE_BASE64").is_err());
        assert!(decode_canonical("", true, "INVALID_FILE_BASE64").is_ok());
    }
}
