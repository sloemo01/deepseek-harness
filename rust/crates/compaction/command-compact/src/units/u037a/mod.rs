//! `/compact` command parsing and manual compaction request construction.
//!
//! Ported from `packages/compaction/command-compact/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const COMPACT_COMMAND_NAME: &str = "compact";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CompactCommandInput {
    pub instructions: Option<String>,
}

/// Parse `/compact [optional focus instructions]`.
pub fn parse_compact_command(raw: &str) -> Option<CompactCommandInput> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("/compact")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let focus = rest.trim();
    Some(CompactCommandInput {
        instructions: if focus.is_empty() {
            None
        } else {
            Some(focus.to_owned())
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bare_and_guided_compact_commands() {
        assert_eq!(
            parse_compact_command("/compact"),
            Some(CompactCommandInput { instructions: None })
        );
        assert_eq!(
            parse_compact_command(" /compact   keep API notes "),
            Some(CompactCommandInput {
                instructions: Some("keep API notes".into())
            })
        );
        assert!(parse_compact_command("/compaction").is_none());
    }
}
