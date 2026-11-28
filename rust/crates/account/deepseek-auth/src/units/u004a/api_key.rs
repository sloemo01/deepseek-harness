//! The one definition of a well-formed API key, mirroring `packages/credentials/credentials/src/api-key.ts`.
//!
//! INTEGRATION POINT: the credentials crate (unit `u007`) owns the canonical implementation; this copy exists
//! because cross-unit dependencies are unavailable during migration. It is byte-for-byte behavior identical —
//! trim surrounding whitespace, reject empty, reject characters outside printable ASCII excluding space
//! (`^[\x21-\x7E]+$`) — and must be replaced by the canonical import when the credentials crate lands.

/// Why a supplied API key cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApiKeyRejection {
    /// The trimmed key is empty (`'empty'`).
    Empty,
    /// The key carries characters no HTTP header can carry (`'illegalCharacters'`).
    IllegalCharacters,
}

/// The verdict on one supplied API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiKeyCheck {
    /// The trimmed key, ready for a header.
    Ok(String),
    /// Why the key cannot be used.
    Rejected(ApiKeyRejection),
}

impl ApiKeyCheck {
    /// Whether the key was accepted.
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
}

/// Judge one *supplied* API key, trimming surrounding whitespace first.
///
/// Trimming is silent because a padded key has one unambiguous reading; every other defect is reported.
/// Matches `normalizeApiKey` in the TypeScript oracle, including Unicode-aware trimming.
pub fn normalize_api_key(raw: &str) -> ApiKeyCheck {
    let value = raw.trim();
    if value.is_empty() {
        return ApiKeyCheck::Rejected(ApiKeyRejection::Empty);
    }
    // `^[\x21-\x7E]+$`: printable ASCII, space excluded. Non-ASCII input fails through its UTF-8 bytes.
    if !value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return ApiKeyCheck::Rejected(ApiKeyRejection::IllegalCharacters);
    }
    ApiKeyCheck::Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_is_silent() {
        assert_eq!(
            normalize_api_key("  sk-abc\t\n"),
            ApiKeyCheck::Ok("sk-abc".to_owned())
        );
    }

    #[test]
    fn blank_is_empty() {
        assert_eq!(
            normalize_api_key("   "),
            ApiKeyCheck::Rejected(ApiKeyRejection::Empty)
        );
        assert_eq!(
            normalize_api_key(""),
            ApiKeyCheck::Rejected(ApiKeyRejection::Empty)
        );
    }

    #[test]
    fn spaces_and_non_ascii_are_illegal() {
        assert_eq!(
            normalize_api_key("sk abc"),
            ApiKeyCheck::Rejected(ApiKeyRejection::IllegalCharacters)
        );
        assert_eq!(
            normalize_api_key("sk-é"),
            ApiKeyCheck::Rejected(ApiKeyRejection::IllegalCharacters)
        );
    }
}
