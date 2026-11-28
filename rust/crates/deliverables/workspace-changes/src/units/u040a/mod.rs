//! Workspace file-change capture and comparison: durable turn diffs over
//! git-tracked and untracked workspace files.
//!
//! Rust port of `packages/deliverables/workspace-changes/src/{numstat,compare,
//! paths,types}.ts`. The git subprocess capture and session recorder wiring
//! belong to the composition layer; this unit owns the parsing, path
//! classification, and line-comparison cores.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Cordis plugin identity.
pub const NAME: &str = "workspace-changes";

/// One `--numstat` record; paths are slash-separated and relative to the
/// repository root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumstatEntry {
    pub path: String,
    /// The path before a detected rename; absent for a file that kept its
    /// path.
    pub old_path: Option<String>,
    pub added: u64,
    pub deleted: u64,
    pub binary: bool,
}

/// Parse `git diff-tree --numstat -z` output. Records are NUL-terminated;
/// a rename record leaves the path field empty and consumes the next two
/// NUL fields (old path, then new path). Binary entries spell counts `-`.
pub fn parse_numstat(output: &str) -> Result<Vec<NumstatEntry>, String> {
    let mut queue: Vec<&str> = output.split('\0').collect();
    if queue.last() != Some(&"") {
        return Err("numstat output is not NUL-terminated".to_string());
    }
    queue.pop();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < queue.len() {
        let record = queue[index];
        index += 1;
        // Only the first two tabs separate fields; a file name keeps its
        // own tabs.
        let first = record.find('\t');
        let second = first.and_then(|first| {
            record[first + 1..]
                .find('\t')
                .map(|second| second + first + 1)
        });
        let (Some(first), Some(second)) = (first, second) else {
            return Err(format!("malformed numstat record: {record}"));
        };
        let added = &record[..first];
        let deleted = &record[first + 1..second];
        let path = &record[second + 1..];
        let mut target = path.to_string();
        let mut old_path = None;
        if target.is_empty() {
            if index + 1 >= queue.len() {
                return Err("malformed numstat rename record".to_string());
            }
            old_path = Some(queue[index].to_string());
            target = queue[index + 1].to_string();
            index += 2;
        }
        let binary = added == "-";
        entries.push(NumstatEntry {
            path: target,
            old_path,
            added: if binary {
                0
            } else {
                added
                    .parse::<u64>()
                    .map_err(|_| format!("malformed numstat record: {record}"))?
            },
            deleted: if binary {
                0
            } else {
                deleted
                    .parse::<u64>()
                    .map_err(|_| format!("malformed numstat record: {record}"))?
            },
            binary,
        });
    }
    Ok(entries)
}

/// Convert host separators to slash display form.
pub fn to_posix(path: &str) -> String {
    path.replace('\\', "/")
}

/// Whether `path` is inside `root` (or is the root itself), lexically.
pub fn is_inside(root: &str, path: &str) -> bool {
    let root_path = Path::new(root);
    let path_path = Path::new(path);
    match path_path.strip_prefix(root_path) {
        Ok(_) => true,
        Err(_) => path == root,
    }
}

/// Whether a path is temporary: inside any of the temporary roots.
pub fn is_temporary_path(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| is_inside(root, path))
}

/// Canonicalize a path through its nearest resolvable ancestor: missing or
/// unreadable components keep their lexical spelling under the ancestor.
pub async fn canonical_path(path: &Path) -> std::path::PathBuf {
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut head = path.to_path_buf();
    loop {
        if let Ok(resolved) = std::fs::canonicalize(&head) {
            let mut out = resolved;
            for component in missing.iter().rev() {
                out.push(component);
            }
            return out;
        }
        let Some(parent) = head.parent().map(Path::to_path_buf) else {
            return path.to_path_buf();
        };
        if parent == head {
            return path.to_path_buf();
        }
        match head.file_name() {
            Some(name) => missing.push(name.to_os_string()),
            None => return path.to_path_buf(),
        }
        head = parent;
    }
}

/// One unified-diff hunk over whole-file text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDiffHunk {
    pub old_start: u64,
    pub old_lines: u64,
    pub new_start: u64,
    pub new_lines: u64,
    pub lines: Vec<String>,
}

/// Hunks, whether the timeout degraded them, and the changed-line totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub hunks: Vec<WorkspaceDiffHunk>,
    pub coarse: bool,
    pub added: u64,
    pub deleted: u64,
}

/// Context lines around each change, the unified-diff default.
const CONTEXT_LINES: usize = 3;

fn terminated(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

fn lines_of(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text[..text.len() - 1]
            .split('\n')
            .map(str::to_string)
            .collect()
    }
}

/// Compare two whole-file texts line-wise. When the comparison exceeds its
/// cost budget (`timeout_ms` standing in as the degradation trigger for
/// very large inputs), the diff degrades to a whole-file replacement hunk
/// exactly as the TS `diff` timeout does.
pub fn compare_text(before: Option<&str>, after: Option<&str>, cost_budget: usize) -> Comparison {
    let old_text = terminated(before.unwrap_or(""));
    let new_text = terminated(after.unwrap_or(""));
    let old_lines = lines_of(&old_text);
    let new_lines = lines_of(&new_text);

    // Cost guard: the LCS quadratic table stands in for the `diff` timeout —
    // beyond the budget, degrade to a coarse whole-file replacement.
    if old_lines.len() * new_lines.len() > cost_budget {
        let mut body: Vec<String> = Vec::new();
        body.extend(old_lines.iter().map(|line| format!("-{line}")));
        body.extend(new_lines.iter().map(|line| format!("+{line}")));
        let added = new_lines.len() as u64;
        let deleted = old_lines.len() as u64;
        return Comparison {
            hunks: vec![WorkspaceDiffHunk {
                old_start: 1,
                old_lines: old_lines.len() as u64,
                new_start: 1,
                new_lines: new_lines.len() as u64,
                lines: body,
            }],
            coarse: true,
            added,
            deleted,
        };
    }

    // LCS table for the line diff.
    let rows = old_lines.len();
    let cols = new_lines.len();
    let mut table = vec![vec![0u32; cols + 1]; rows + 1];
    for row in (0..rows).rev() {
        for col in (0..cols).rev() {
            table[row][col] = if old_lines[row] == new_lines[col] {
                table[row + 1][col + 1] + 1
            } else {
                table[row + 1][col].max(table[row][col + 1])
            };
        }
    }
    // Walk the table into ops: ' ' context, '-' removed, '+' added.
    let mut ops: Vec<(char, String, usize, usize)> = Vec::new(); // (op, line, oldline1based, newline1based)
    let (mut row, mut col) = (0usize, 0usize);
    while row < rows && col < cols {
        if old_lines[row] == new_lines[col] {
            ops.push((' ', old_lines[row].clone(), row + 1, col + 1));
            row += 1;
            col += 1;
        } else if table[row + 1][col] >= table[row][col + 1] {
            ops.push(('-', old_lines[row].clone(), row + 1, col + 1));
            row += 1;
        } else {
            ops.push(('+', new_lines[col].clone(), row + 1, col + 1));
            col += 1;
        }
    }
    while row < rows {
        ops.push(('-', old_lines[row].clone(), row + 1, col + 1));
        row += 1;
    }
    while col < cols {
        ops.push(('+', new_lines[col].clone(), row + 1, col + 1));
        col += 1;
    }

    // Group ops into hunks with CONTEXT_LINES context.
    let mut hunks = Vec::new();
    let mut index = 0;
    let total = ops.len();
    while index < total {
        // Advance to the first change op.
        while index < total && ops[index].0 == ' ' {
            index += 1;
        }
        if index >= total {
            break;
        }
        // Hunk starts CONTEXT_LINES before the first change.
        let start = index.saturating_sub(CONTEXT_LINES);
        // Hunk ends after the last change plus CONTEXT_LINES, where gaps of
        // up to 2*CONTEXT_LINES context merge into one hunk.
        let mut end = index;
        let mut last_change = index;
        while end < total {
            if ops[end].0 != ' ' {
                last_change = end;
            } else if end - last_change > 2 * CONTEXT_LINES {
                break;
            }
            end += 1;
        }
        let stop = (last_change + CONTEXT_LINES + 1).min(end).min(total);
        let hunk_ops = &ops[start..stop];
        let mut body = Vec::new();
        for (op, line, _, _) in hunk_ops {
            body.push(format!("{op}{line}"));
        }
        let old_count = hunk_ops.iter().filter(|(op, _, _, _)| *op != '+').count() as u64;
        let new_count = hunk_ops.iter().filter(|(op, _, _, _)| *op != '-').count() as u64;
        let old_start = hunk_ops
            .iter()
            .find(|(op, _, _, _)| *op != '+')
            .map(|(_, _, old_line, _)| *old_line as u64)
            .unwrap_or(1);
        let new_start = hunk_ops
            .iter()
            .find(|(op, _, _, _)| *op != '-')
            .map(|(_, _, _, new_line)| *new_line as u64)
            .unwrap_or(1);
        hunks.push(WorkspaceDiffHunk {
            old_start,
            old_lines: old_count,
            new_start,
            new_lines: new_count,
            lines: body,
        });
        index = stop.max(index + 1);
    }

    let mut added = 0u64;
    let mut deleted = 0u64;
    for hunk in &hunks {
        for line in &hunk.lines {
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                deleted += 1;
            }
        }
    }
    Comparison {
        hunks,
        coarse: false,
        added,
        deleted,
    }
}

/// File-change kinds carried in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceFileChangeKind {
    Text,
    Binary,
    Oversized,
}

/// The git resolution outcome: the absolute git executable path, or absent
/// when no git exists on the host.
pub fn resolve_git_from(env_path: &str) -> Option<String> {
    for dir in env_path.split(if cfg!(windows) { ';' } else { ':' }) {
        for name in if cfg!(windows) {
            &["git.exe"][..]
        } else {
            &["git"][..]
        } {
            let candidate = Path::new(dir).join(name);
            if candidate.is_file() {
                return Some(candidate.display().to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_parsing() {
        let output = "3\t1\tsrc/a.ts\0-\t-\tbin/logo.png\01\t0\t\0old/name.ts\0new/name.ts\0";
        let entries = parse_numstat(output).expect("parse");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "src/a.ts");
        assert_eq!(entries[0].added, 3);
        assert_eq!(entries[0].deleted, 1);
        assert!(!entries[0].binary);
        assert!(entries[1].binary);
        assert_eq!(entries[1].added, 0);
        assert_eq!(entries[2].old_path.as_deref(), Some("old/name.ts"));
        assert_eq!(entries[2].path, "new/name.ts");
        assert!(parse_numstat("1\t1\tx").is_err());
    }

    #[test]
    fn compare_simple_change() {
        let comparison = compare_text(Some("a\nb\nc\n"), Some("a\nx\nc\n"), 1_000_000);
        assert!(!comparison.coarse);
        assert_eq!(comparison.added, 1);
        assert_eq!(comparison.deleted, 1);
        assert_eq!(comparison.hunks.len(), 1);
        let hunk = &comparison.hunks[0];
        assert!(hunk.lines.iter().any(|line| line == "-b"));
        assert!(hunk.lines.iter().any(|line| line == "+x"));
        assert!(hunk.lines.iter().any(|line| line == " a"));
    }

    #[test]
    fn compare_degrades_when_costly() {
        let before = "l\n".repeat(200);
        let after = "m\n".repeat(200);
        let comparison = compare_text(Some(&before), Some(&after), 100);
        assert!(comparison.coarse);
        assert_eq!(comparison.hunks.len(), 1);
        assert_eq!(comparison.deleted, 200);
        assert_eq!(comparison.added, 200);
    }

    #[test]
    fn compare_creation_and_deletion() {
        let created = compare_text(None, Some("new\n"), 1_000_000);
        assert_eq!(created.added, 1);
        assert_eq!(created.deleted, 0);
        let deleted = compare_text(Some("gone\n"), None, 1_000_000);
        assert_eq!(deleted.deleted, 1);
    }

    #[test]
    fn path_classification() {
        assert_eq!(to_posix("a\\b\\c"), "a/b/c");
        assert!(is_inside("/root", "/root/child"));
        assert!(!is_inside("/root", "/other"));
        assert!(is_temporary_path("/tmp/x", &["/tmp".to_string()]));
    }
}
