//! JSONL generation discovery, selection, and physical stat identity.
//!
//! Matches `packages/session/session-persistence-jsonl/src/generation.ts`.

use crate::codec::{JsonlCompression, parse_generation_log_filename};
use dsh_session_session_format::{
    GenerationEntry, GenerationStatus, SessionFormatError, classify_generation,
    select_highest_generation,
};

/// Stat identity captured together with exact generation bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonlPhysicalIdentity {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
}

/// Discover all canonical generation entries for `compression` in a directory listing,
/// sorted ascending by format version.
pub fn discover_generations(
    filenames: &[&str],
    compression: JsonlCompression,
) -> Vec<GenerationEntry> {
    let mut entries: Vec<GenerationEntry> = filenames
        .iter()
        .filter_map(|&name| {
            parse_generation_log_filename(name, compression).map(|version| GenerationEntry {
                version,
                filename: name.to_owned(),
            })
        })
        .collect();
    entries.sort_by_key(|entry| entry.version);
    entries
}

/// Select and classify the highest canonical generation in a directory listing.
pub fn select_generation(
    filenames: &[&str],
    compression: JsonlCompression,
    current_version: u64,
) -> Result<Option<(GenerationEntry, GenerationStatus)>, SessionFormatError> {
    let entries = discover_generations(filenames, compression);
    let Some(highest) = select_highest_generation(&entries) else {
        return Ok(None);
    };
    let status = classify_generation(highest.version, current_version)?;
    Ok(Some((highest.clone(), status)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_highest_canonical_generation_ignoring_non_canonical_entries() {
        let files = [
            "session.jsonl.zstd",
            "session.v2.jsonl.zstd",
            "session.v4.jsonl.zstd.tmp",
            "session.lock",
            "session.v3.jsonl.zstd",
        ];
        let (entry, status) = select_generation(&files, JsonlCompression::Zstd, 4)
            .unwrap()
            .unwrap();
        assert_eq!(entry.version, 3);
        assert_eq!(entry.filename, "session.v3.jsonl.zstd");
        assert_eq!(status, GenerationStatus::Historical { from_version: 3 });
    }
}
