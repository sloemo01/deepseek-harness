//! Canonical raw log basename shared by every generation-addressed Session artifact.
//!
//! Matches `packages/session/session-format/src/filename.ts`.

use crate::error::SessionFormatError;
use dsh_core::ids::MAX_SAFE_INTEGER;

/// Name the raw JSONL log of one immutable Session format generation.
///
/// Version 0 keeps `session.jsonl`; every later generation carries a lowercase
/// numeric `.vN` component before `.jsonl`.
pub fn session_format_log_filename(version: u64) -> Result<String, SessionFormatError> {
    if version > MAX_SAFE_INTEGER {
        return Err(SessionFormatError::InvalidVersion {
            subject: "Session log generation version".into(),
            value: version,
        });
    }
    if version == 0 {
        Ok("session.jsonl".into())
    } else {
        Ok(format!("session.v{version}.jsonl"))
    }
}

/// Read the generation named by one raw JSONL log basename.
///
/// Temporary, uppercase, leading-zero, `.v0`, and compression-suffixed names are
/// not canonical and return `None`.
pub fn parse_session_format_log_filename(filename: &str) -> Option<u64> {
    if filename == "session.jsonl" {
        return Some(0);
    }
    let rest = filename.strip_prefix("session.v")?.strip_suffix(".jsonl")?;
    if rest.is_empty() {
        return None;
    }
    let bytes = rest.as_bytes();
    // Reject leading zero (`v0`, `v01`) and non-ASCII digits.
    if bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let version = rest.parse::<u64>().ok()?;
    (version <= MAX_SAFE_INTEGER).then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_canonical_generation_filenames() {
        assert_eq!(session_format_log_filename(0).unwrap(), "session.jsonl");
        assert_eq!(session_format_log_filename(1).unwrap(), "session.v1.jsonl");
        assert_eq!(session_format_log_filename(4).unwrap(), "session.v4.jsonl");
        assert!(session_format_log_filename(MAX_SAFE_INTEGER + 1).is_err());

        assert_eq!(parse_session_format_log_filename("session.jsonl"), Some(0));
        assert_eq!(
            parse_session_format_log_filename("session.v1.jsonl"),
            Some(1)
        );
        assert_eq!(
            parse_session_format_log_filename("session.v4.jsonl"),
            Some(4)
        );

        // Non-canonical names must be rejected.
        for bad in [
            "session.v0.jsonl",
            "session.v01.jsonl",
            "session.V1.jsonl",
            "session.v4.jsonl.zstd",
            "session.v4.jsonl.tmp",
            "session.v.jsonl",
            "other.jsonl",
        ] {
            assert_eq!(parse_session_format_log_filename(bad), None, "bad={bad}");
        }
    }
}
