//! Parsing of `git diff-tree --numstat -z` output.
//!
//! Ported from `packages/deliverables/workspace-changes/src/numstat.ts`.

use std::collections::VecDeque;

use dsh_prelude::serde::{Deserialize, Serialize};

/// One `--numstat` record; paths are slash-separated and repository-relative.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct NumstatEntry {
    pub path: String,
    /// The path before a detected rename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub added: usize,
    pub deleted: usize,
    pub binary: bool,
}

/// Parse NUL-terminated numstat records.
pub fn parse_numstat(output: &str) -> Result<Vec<NumstatEntry>, String> {
    let mut queue: VecDeque<&str> = output.split('\0').collect();
    if queue.back().copied() != Some("") {
        return Err("numstat output is not NUL-terminated".to_string());
    }
    queue.pop_back();
    let mut entries = Vec::new();
    while let Some(record) = queue.pop_front() {
        // Only the first two tabs separate fields; a file name keeps its own tabs.
        let first = record.find('\t');
        let second =
            first.and_then(|first| record[first + 1..].find('\t').map(|next| first + 1 + next));
        let (first, second) = match (first, second) {
            (Some(first), Some(second)) => (first, second),
            _ => return Err(format!("malformed numstat record: {record}")),
        };
        let added = &record[..first];
        let deleted = &record[first + 1..second];
        let path = &record[second + 1..];
        let mut target = path.to_string();
        let mut old_path = None;
        if target.is_empty() {
            let Some(old) = queue.pop_front() else {
                return Err("malformed numstat rename record".to_string());
            };
            let Some(renamed) = queue.pop_front() else {
                return Err("malformed numstat rename record".to_string());
            };
            old_path = Some(old.to_string());
            target = renamed.to_string();
        }
        let binary = added == "-";
        entries.push(NumstatEntry {
            path: target,
            old_path,
            added: if binary {
                0
            } else {
                added.parse::<usize>().unwrap_or(0)
            },
            deleted: if binary {
                0
            } else {
                deleted.parse::<usize>().unwrap_or(0)
            },
            binary,
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_binary_and_rename_records() {
        let output = [
            "3\t1\tsrc/a.ts",
            "-\t-\timg.png",
            "2\t0\t",
            "old.txt",
            "new.txt",
            "",
        ]
        .join("\0");
        assert_eq!(
            parse_numstat(&output).unwrap(),
            vec![
                NumstatEntry {
                    path: "src/a.ts".into(),
                    old_path: None,
                    added: 3,
                    deleted: 1,
                    binary: false
                },
                NumstatEntry {
                    path: "img.png".into(),
                    old_path: None,
                    added: 0,
                    deleted: 0,
                    binary: true
                },
                NumstatEntry {
                    path: "new.txt".into(),
                    old_path: Some("old.txt".into()),
                    added: 2,
                    deleted: 0,
                    binary: false,
                },
            ]
        );
        assert_eq!(parse_numstat("").unwrap(), vec![]);
    }

    #[test]
    fn rejects_malformed_records() {
        assert!(
            parse_numstat("1\t1\ta.txt")
                .unwrap_err()
                .contains("NUL-terminated")
        );
        assert!(
            parse_numstat("garbage\0")
                .unwrap_err()
                .contains("malformed numstat record")
        );
        assert!(
            parse_numstat("1\t0\t\0old.txt\0")
                .unwrap_err()
                .contains("rename")
        );
    }

    #[test]
    fn keeps_tabs_inside_file_names() {
        let output = ["1\t0\ta\tb.txt", "2\t0\t", "old\tx", "new\ty", ""].join("\0");
        let entries = parse_numstat(&output).unwrap();
        assert_eq!(entries[0].path, "a\tb.txt");
        assert_eq!(entries[1].path, "new\ty");
        assert_eq!(entries[1].old_path.as_deref(), Some("old\tx"));
    }
}
