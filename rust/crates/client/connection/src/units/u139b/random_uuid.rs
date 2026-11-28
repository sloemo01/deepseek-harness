//! RFC 4122 version 4 UUID generation for client-side wire correlation.

/// Generate a random UUID in the exact lowercase hyphenated wire form. The
/// browser implementation masks bytes from `crypto.getRandomValues`; the Rust
/// implementation uses the same RFC 4122 version/variant bit layout through `uuid`.
pub fn random_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mints_lowercase_v4_uuid() {
        let id = random_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(id.as_bytes()[14], b'4');
        assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        assert!(
            id.bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        );
    }
}
