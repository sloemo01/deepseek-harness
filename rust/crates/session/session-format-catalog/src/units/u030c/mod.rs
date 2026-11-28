//! Session format generation catalog (`v0..=v4`, current = `v4`).
//!
//! Ported from `packages/session/session-format-catalog/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const CURRENT_SESSION_FORMAT_VERSION: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum GenerationStatus {
    Legacy,
    Current,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionFormatGeneration {
    pub version: u32,
    pub status: GenerationStatus,
    pub directory_name: String,
    pub summary: String,
}

/// Return the canonical catalog of all committed session format generations (`v0..=v4`).
pub fn session_format_catalog() -> Vec<SessionFormatGeneration> {
    vec![
        SessionFormatGeneration {
            version: 0,
            status: GenerationStatus::Legacy,
            directory_name: "v0".into(),
            summary: "Unsequenced prototype log".into(),
        },
        SessionFormatGeneration {
            version: 1,
            status: GenerationStatus::Legacy,
            directory_name: "v1".into(),
            summary: "Contiguous 0-based event seqs".into(),
        },
        SessionFormatGeneration {
            version: 2,
            status: GenerationStatus::Legacy,
            directory_name: "v2".into(),
            summary: "Explicit surfaceOp semantics".into(),
        },
        SessionFormatGeneration {
            version: 3,
            status: GenerationStatus::Legacy,
            directory_name: "v3".into(),
            summary: "sourceEventSeqs and ignorable flags".into(),
        },
        SessionFormatGeneration {
            version: 4,
            status: GenerationStatus::Current,
            directory_name: "v4".into(),
            summary: "Seeded fork boundary and delegation depth".into(),
        },
    ]
}

/// Compute the sequence of adjacent version hops `(v, v+1)` from `from` to `CURRENT_SESSION_FORMAT_VERSION`.
pub fn migration_hops_to_current(from: u32) -> Option<Vec<(u32, u32)>> {
    if from > CURRENT_SESSION_FORMAT_VERSION {
        return None;
    }
    Some(
        (from..CURRENT_SESSION_FORMAT_VERSION)
            .map(|v| (v, v + 1))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_v0_through_v4() {
        let cat = session_format_catalog();
        assert_eq!(cat.len(), 5);
        assert_eq!(cat.last().unwrap().version, CURRENT_SESSION_FORMAT_VERSION);
        assert_eq!(
            migration_hops_to_current(1).unwrap(),
            vec![(1, 2), (2, 3), (3, 4)]
        );
        assert!(migration_hops_to_current(5).is_none());
    }
}
