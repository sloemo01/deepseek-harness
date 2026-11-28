//! Contextual result-time diffs for write/edit/apply_patch.
//!
//! The oracle uses the `diff` package's unified-patch hunks with three lines of
//! context. This module implements the same externally visible line-level
//! contract natively: common context is copied into both sides, pure insertions
//! into empty content have `old_text: null`, no patch syntax or `\ No newline`
//! marker leaks into card text, and nearby changes coalesce into one hunk.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const DIFF_CONTEXT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    #[serde(rename = "oldText")]
    pub old_text: Option<String>,
    #[serde(rename = "newText")]
    pub new_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equal,
    Delete,
    Insert,
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// Compute a compact line operation script. For files small enough for an LCS
/// table this is a minimal line diff; very large adversarial inputs fall back
/// to prefix/suffix plus one replacement so memory remains bounded.
fn diff_ops(before: &[&str], after: &[&str]) -> Vec<(Op, usize, usize)> {
    let mut prefix = 0;
    while prefix < before.len() && prefix < after.len() && before[prefix] == after[prefix] {
        prefix += 1;
    }
    let mut before_end = before.len();
    let mut after_end = after.len();
    while before_end > prefix
        && after_end > prefix
        && before[before_end - 1] == after[after_end - 1]
    {
        before_end -= 1;
        after_end -= 1;
    }

    let old_mid = &before[prefix..before_end];
    let new_mid = &after[prefix..after_end];
    let mut middle = Vec::new();
    let cells = old_mid.len().saturating_mul(new_mid.len());
    if cells <= 4_000_000 {
        let width = new_mid.len() + 1;
        let mut lcs = vec![0u32; (old_mid.len() + 1) * width];
        for old_index in (0..old_mid.len()).rev() {
            for new_index in (0..new_mid.len()).rev() {
                let value = if old_mid[old_index] == new_mid[new_index] {
                    lcs[(old_index + 1) * width + new_index + 1] + 1
                } else {
                    lcs[(old_index + 1) * width + new_index]
                        .max(lcs[old_index * width + new_index + 1])
                };
                lcs[old_index * width + new_index] = value;
            }
        }
        let mut old_index = 0;
        let mut new_index = 0;
        while old_index < old_mid.len() && new_index < new_mid.len() {
            if old_mid[old_index] == new_mid[new_index] {
                middle.push((Op::Equal, prefix + old_index, prefix + new_index));
                old_index += 1;
                new_index += 1;
            } else if lcs[(old_index + 1) * width + new_index]
                >= lcs[old_index * width + new_index + 1]
            {
                middle.push((Op::Delete, prefix + old_index, prefix + new_index));
                old_index += 1;
            } else {
                middle.push((Op::Insert, prefix + old_index, prefix + new_index));
                new_index += 1;
            }
        }
        while old_index < old_mid.len() {
            middle.push((Op::Delete, prefix + old_index, new_mid.len() + prefix));
            old_index += 1;
        }
        while new_index < new_mid.len() {
            middle.push((Op::Insert, before_end, prefix + new_index));
            new_index += 1;
        }
    } else {
        for index in 0..old_mid.len() {
            middle.push((Op::Delete, prefix + index, prefix));
        }
        for index in 0..new_mid.len() {
            middle.push((Op::Insert, before_end, prefix + index));
        }
    }

    let mut ops = Vec::new();
    for index in 0..prefix {
        ops.push((Op::Equal, index, index));
    }
    ops.extend(middle);
    for offset in 0..(before.len() - before_end) {
        ops.push((Op::Equal, before_end + offset, after_end + offset));
    }
    ops
}

/// Compute one card diff per unified hunk, with `DIFF_CONTEXT` lines of
/// context on each side. Identical texts return an empty list.
pub fn compute_hunk_diffs(path: &str, before: &str, after: &str) -> Vec<FileDiff> {
    if before == after {
        return Vec::new();
    }
    let old_lines = split_lines(before);
    let new_lines = split_lines(after);
    let ops = diff_ops(&old_lines, &new_lines);
    if ops.iter().all(|(op, _, _)| *op == Op::Equal) {
        return Vec::new();
    }

    // Groups contain every change plus up to context lines on both sides.
    // Changes separated by at most 2*context equal lines coalesce, exactly like
    // unified-diff hunk formation.
    let mut groups: Vec<(usize, usize)> = Vec::new(); // op-index ranges [start,end)
    for (index, (op, _, _)) in ops.iter().enumerate() {
        if *op == Op::Equal {
            continue;
        }
        let start = index.saturating_sub(DIFF_CONTEXT);
        let end = (index + DIFF_CONTEXT + 1).min(ops.len());
        if let Some(last) = groups.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        groups.push((start, end));
    }

    groups
        .into_iter()
        .map(|(start, end)| {
            let mut old_text = Vec::new();
            let mut new_text = Vec::new();
            // Adjacent inserts/deletes in one hunk retain file order through
            // their positions; context goes to both sides.
            let mut seen: std::collections::BTreeSet<(usize, usize)> = Default::default();
            for (op, old_index, new_index) in &ops[start..end] {
                if !seen.insert((*old_index, *new_index)) && *op != Op::Equal {
                    continue;
                }
                match op {
                    Op::Equal => {
                        if let Some(line) = old_lines.get(*old_index) {
                            old_text.push((*line).to_owned());
                        }
                        if let Some(line) = new_lines.get(*new_index) {
                            new_text.push((*line).to_owned());
                        }
                    }
                    Op::Delete => {
                        if let Some(line) = old_lines.get(*old_index) {
                            old_text.push((*line).to_owned());
                        }
                    }
                    Op::Insert => {
                        if let Some(line) = new_lines.get(*new_index) {
                            new_text.push((*line).to_owned());
                        }
                    }
                }
            }
            FileDiff {
                path: path.to_owned(),
                old_text: (!old_text.is_empty()).then(|| old_text.join("\n")),
                new_text: new_text.join("\n"),
            }
        })
        .collect()
}

pub fn diffs_from_meta(value: &dsh_prelude::serde_json::Value) -> Option<Vec<FileDiff>> {
    let diffs = value.get("diffs")?.as_array()?;
    if diffs.is_empty() {
        return None;
    }
    diffs
        .iter()
        .map(|diff| dsh_prelude::serde_json::from_value(diff.clone()).ok())
        .collect()
}

pub fn stopped_from_meta(value: &dsh_prelude::serde_json::Value) -> bool {
    value.get("stopped").and_then(|value| value.as_bool()) == Some(true)
}

pub fn path_from_meta(value: &dsh_prelude::serde_json::Value) -> Option<String> {
    value
        .get("path")
        .and_then(|value| value.as_str())
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_hunk_contains_three_context_lines() {
        let before = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let after = "1\n2\n3\n4\nchanged\n6\n7\n8\n9\n";
        let diffs = compute_hunk_diffs("f", before, after);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].old_text.as_deref(), Some("2\n3\n4\n5\n6\n7\n8"));
        assert_eq!(diffs[0].new_text, "2\n3\n4\nchanged\n6\n7\n8");
    }

    #[test]
    fn empty_file_insertion_has_null_old_text() {
        let diffs = compute_hunk_diffs("f", "", "new\n");
        assert_eq!(diffs[0].old_text, None);
        assert_eq!(diffs[0].new_text, "new");
    }
}
