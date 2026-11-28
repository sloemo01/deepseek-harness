//! Agent instruction discovery (`AGENTS.md`, `CLAUDE.md`) from workspace root down to cwd.
//!
//! Ported from `packages/context/agent-instructions/src/index.ts`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};

pub const DEFAULT_INSTRUCTION_FILENAMES: &[&str] = &["AGENTS.md", "CLAUDE.md"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DiscoveredInstructionFile {
    pub path: PathBuf,
    pub content: String,
}

/// Walk from `root` down to `cwd` collecting existing instruction files in ancestor-first order.
pub fn discover_agent_instructions(
    root: &Path,
    cwd: &Path,
    filenames: &[&str],
) -> Vec<DiscoveredInstructionFile> {
    let mut dirs = Vec::new();
    let mut cursor = Some(cwd);
    while let Some(dir) = cursor {
        dirs.push(dir.to_path_buf());
        if dir == root {
            break;
        }
        cursor = dir.parent();
    }
    dirs.reverse();

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        for name in filenames {
            let candidate = dir.join(name);
            if candidate.is_file() {
                let canon = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
                if seen.insert(canon.clone())
                    && let Ok(content) = fs::read_to_string(&canon)
                    && !content.trim().is_empty()
                {
                    out.push(DiscoveredInstructionFile {
                        path: canon,
                        content,
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_instructions_ancestor_first() {
        let base = std::env::temp_dir().join(format!(
            "dsh-agent-instr-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        let sub = base.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(base.join("AGENTS.md"), "root rules").unwrap();
        fs::write(sub.join("AGENTS.md"), "sub rules").unwrap();

        let found = discover_agent_instructions(&base, &sub, DEFAULT_INSTRUCTION_FILENAMES);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].content, "root rules");
        assert_eq!(found[1].content, "sub rules");

        let _ = fs::remove_dir_all(&base);
    }
}
