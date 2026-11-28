//! Line comparison of two whole-file texts, bounded by a timeout that degrades
//! to whole-file replacement.
//!
//! Ported from `packages/deliverables/workspace-changes/src/compare.ts`; the
//! edit traversal mirrors the `diff` package's synchronous Myers implementation.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::types::WorkspaceDiffHunk;

/// Context lines around each change, the unified-diff default.
const CONTEXT_LINES: usize = 3;

/// Hunks, whether the timeout degraded them, and the changed-line totals they carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub hunks: Vec<WorkspaceDiffHunk>,
    pub coarse: bool,
    pub added: usize,
    pub deleted: usize,
}

/// A side's text with every line terminated.
fn terminated(text: Option<&str>) -> String {
    let text = text.unwrap_or("");
    if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

/// Content lines of a terminated text; empty text is zero lines.
fn lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text[..text.len() - 1]
            .split('\n')
            .map(str::to_string)
            .collect()
    }
}

#[derive(Debug)]
struct Component {
    count: usize,
    added: bool,
    removed: bool,
    previous: Option<Rc<Component>>,
}

#[derive(Clone)]
struct PathEnd {
    old_pos: isize,
    last_component: Option<Rc<Component>>,
}

fn add_to_path(path: &PathEnd, added: bool, removed: bool, old_pos_inc: isize) -> PathEnd {
    let old_pos = path.old_pos + old_pos_inc;
    if let Some(last) = &path.last_component
        && last.added == added
        && last.removed == removed
    {
        return PathEnd {
            old_pos,
            last_component: Some(Rc::new(Component {
                count: last.count + 1,
                added,
                removed,
                previous: last.previous.clone(),
            })),
        };
    }
    PathEnd {
        old_pos,
        last_component: Some(Rc::new(Component {
            count: 1,
            added,
            removed,
            previous: path.last_component.clone(),
        })),
    }
}

fn extract_common(
    base_path: &mut PathEnd,
    new_tokens: &[String],
    old_tokens: &[String],
    diagonal_path: isize,
) -> isize {
    let new_len = new_tokens.len() as isize;
    let old_len = old_tokens.len() as isize;
    let mut old_pos = base_path.old_pos;
    let mut new_pos = old_pos - diagonal_path;
    let mut common_count = 0usize;
    while new_pos + 1 < new_len
        && old_pos + 1 < old_len
        && old_tokens[(old_pos + 1) as usize] == new_tokens[(new_pos + 1) as usize]
    {
        new_pos += 1;
        old_pos += 1;
        common_count += 1;
    }
    if common_count > 0 {
        base_path.last_component = Some(Rc::new(Component {
            count: common_count,
            added: false,
            removed: false,
            previous: base_path.last_component.clone(),
        }));
    }
    base_path.old_pos = old_pos;
    new_pos
}

#[derive(Clone, Debug)]
struct Change {
    added: bool,
    removed: bool,
    lines: Vec<String>,
}

fn build_values(
    last_component: Option<Rc<Component>>,
    new_tokens: &[String],
    old_tokens: &[String],
) -> Vec<Change> {
    let mut components = Vec::new();
    let mut cursor = last_component;
    while let Some(component) = cursor {
        cursor = component.previous.clone();
        components.push(component);
    }
    components.reverse();

    let mut new_pos = 0usize;
    let mut old_pos = 0usize;
    let mut changes = Vec::new();
    for component in components {
        let count = component.count;
        let lines = if component.removed {
            let value = old_tokens[old_pos..old_pos + count].to_vec();
            old_pos += count;
            value
        } else {
            let value = new_tokens[new_pos..new_pos + count].to_vec();
            new_pos += count;
            if !component.added {
                old_pos += count;
            }
            value
        };
        changes.push(Change {
            added: component.added,
            removed: component.removed,
            lines,
        });
    }
    changes
}

/// Myers line diff following jsdiff's edit-length loop. `None` means the timeout passed.
fn diff_lines(
    old_tokens: &[String],
    new_tokens: &[String],
    timeout: Duration,
) -> Option<Vec<Change>> {
    let new_len = new_tokens.len() as isize;
    let old_len = old_tokens.len() as isize;
    let mut edit_length = 1isize;
    let max_edit_length = new_len + old_len;
    let abort_after = Instant::now().checked_add(timeout);
    let mut best_path: HashMap<isize, PathEnd> = HashMap::new();
    best_path.insert(
        0,
        PathEnd {
            old_pos: -1,
            last_component: None,
        },
    );

    let mut first = best_path.get(&0).cloned().unwrap_or(PathEnd {
        old_pos: -1,
        last_component: None,
    });
    let mut new_pos = extract_common(&mut first, new_tokens, old_tokens, 0);
    best_path.insert(0, first.clone());
    if first.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
        return Some(build_values(first.last_component, new_tokens, old_tokens));
    }

    let mut min_diagonal_to_consider = isize::MIN;
    let mut max_diagonal_to_consider = isize::MAX;

    while edit_length <= max_edit_length
        && abort_after.is_none_or(|deadline| Instant::now() <= deadline)
    {
        let lower = if min_diagonal_to_consider == isize::MIN {
            -edit_length
        } else {
            min_diagonal_to_consider.max(-edit_length)
        };
        let upper = if max_diagonal_to_consider == isize::MAX {
            edit_length
        } else {
            max_diagonal_to_consider.min(edit_length)
        };
        let mut diagonal_path = lower;
        let mut finished = None;
        while diagonal_path <= upper {
            let remove_path = best_path.remove(&(diagonal_path - 1));
            let add_path = best_path.get(&(diagonal_path + 1)).cloned();
            let can_add = add_path.as_ref().is_some_and(|path| {
                let add_path_new_pos = path.old_pos - diagonal_path;
                0 <= add_path_new_pos && add_path_new_pos < new_len
            });
            let can_remove = remove_path
                .as_ref()
                .is_some_and(|path| path.old_pos + 1 < old_len);
            if !can_add && !can_remove {
                best_path.remove(&diagonal_path);
                diagonal_path += 2;
                continue;
            }

            let mut base_path = if !can_remove
                || (can_add
                    && remove_path.as_ref().is_some_and(|remove| {
                        add_path
                            .as_ref()
                            .is_some_and(|add| remove.old_pos < add.old_pos)
                    })) {
                add_to_path(
                    add_path.as_ref().expect("an insertable path"),
                    true,
                    false,
                    0,
                )
            } else {
                add_to_path(
                    remove_path.as_ref().expect("a removable path"),
                    false,
                    true,
                    1,
                )
            };
            new_pos = extract_common(&mut base_path, new_tokens, old_tokens, diagonal_path);
            if base_path.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
                finished = Some(base_path);
                break;
            }
            best_path.insert(diagonal_path, base_path.clone());
            if base_path.old_pos + 1 >= old_len {
                max_diagonal_to_consider = max_diagonal_to_consider.min(diagonal_path - 1);
            }
            if new_pos + 1 >= new_len {
                min_diagonal_to_consider = min_diagonal_to_consider.max(diagonal_path + 1);
            }
            diagonal_path += 2;
        }
        if let Some(done) = finished {
            return Some(build_values(done.last_component, new_tokens, old_tokens));
        }
        edit_length += 1;
    }
    None
}

fn patch_hunks(mut diff: Vec<Change>) -> Vec<WorkspaceDiffHunk> {
    // Append an empty value to make cleanup easier, exactly as structuredPatch does.
    diff.push(Change {
        added: false,
        removed: false,
        lines: Vec::new(),
    });
    let context = CONTEXT_LINES;
    let context_lines = |lines: &[String]| {
        lines
            .iter()
            .map(|entry| format!(" {entry}"))
            .collect::<Vec<_>>()
    };
    let mut hunks = Vec::new();
    let mut old_range_start = 0usize;
    let mut new_range_start = 0usize;
    let mut cur_range: Vec<String> = Vec::new();
    let mut old_line = 1usize;
    let mut new_line = 1usize;

    for index in 0..diff.len() {
        let current = diff[index].clone();
        if current.added || current.removed {
            if old_range_start == 0 {
                old_range_start = old_line;
                new_range_start = new_line;
                if index > 0 {
                    let prev = &diff[index - 1];
                    cur_range = if context > 0 {
                        let start = prev.lines.len().saturating_sub(context);
                        context_lines(&prev.lines[start..])
                    } else {
                        Vec::new()
                    };
                    old_range_start = old_range_start.saturating_sub(cur_range.len());
                    new_range_start = new_range_start.saturating_sub(cur_range.len());
                }
            }
            for line in &current.lines {
                cur_range.push(format!("{}{line}", if current.added { '+' } else { '-' }));
            }
            if current.added {
                new_line += current.lines.len();
            } else {
                old_line += current.lines.len();
            }
        } else {
            if old_range_start != 0 {
                if current.lines.len() <= context * 2 && index < diff.len().saturating_sub(2) {
                    cur_range.extend(context_lines(&current.lines));
                } else {
                    let context_size = current.lines.len().min(context);
                    cur_range.extend(context_lines(&current.lines[..context_size]));
                    hunks.push(WorkspaceDiffHunk {
                        old_start: old_range_start,
                        old_lines: old_line - old_range_start + context_size,
                        new_start: new_range_start,
                        new_lines: new_line - new_range_start + context_size,
                        lines: std::mem::take(&mut cur_range),
                    });
                    old_range_start = 0;
                    new_range_start = 0;
                }
            }
            old_line += current.lines.len();
            new_line += current.lines.len();
        }
    }
    hunks
}

fn counts(hunks: &[WorkspaceDiffHunk]) -> (usize, usize) {
    let mut added = 0;
    let mut deleted = 0;
    for hunk in hunks {
        for line in &hunk.lines {
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                deleted += 1;
            }
        }
    }
    (added, deleted)
}

/// Compare two texts line by line. A side that is `None` means the file did not exist.
pub fn compare_text(before: Option<&str>, after: Option<&str>, timeout_ms: u64) -> Comparison {
    let old_text = terminated(before);
    let new_text = terminated(after);
    let old_lines = lines(&old_text);
    let new_lines = lines(&new_text);
    let patch = diff_lines(&old_lines, &new_lines, Duration::from_millis(timeout_ms));
    let (hunks, coarse) = if let Some(diff) = patch {
        (patch_hunks(diff), false)
    } else {
        (
            vec![WorkspaceDiffHunk {
                old_start: 1,
                old_lines: old_lines.len(),
                new_start: 1,
                new_lines: new_lines.len(),
                lines: old_lines
                    .iter()
                    .map(|line| format!("-{line}"))
                    .chain(new_lines.iter().map(|line| format!("+{line}")))
                    .collect(),
            }],
            true,
        )
    };
    let (added, deleted) = counts(&hunks);
    Comparison {
        hunks,
        coarse,
        added,
        deleted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yields_unified_hunks_with_context_and_counts_only_changed_lines() {
        let before = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"].join("\n");
        let after = ["a", "b", "c", "D", "e", "f", "g", "h", "i", "j", "k"].join("\n");
        let result = compare_text(Some(&before), Some(&after), 100);
        assert!(!result.coarse);
        assert_eq!((result.added, result.deleted), (2, 1));
        assert_eq!(
            result.hunks,
            vec![WorkspaceDiffHunk {
                old_start: 1,
                old_lines: 10,
                new_start: 1,
                new_lines: 11,
                lines: vec![
                    " a".into(),
                    " b".into(),
                    " c".into(),
                    "-d".into(),
                    "+D".into(),
                    " e".into(),
                    " f".into(),
                    " g".into(),
                    " h".into(),
                    " i".into(),
                    " j".into(),
                    "+k".into()
                ],
            }]
        );
        let far_before = format!("{before}\n{}end", "z\n".repeat(10));
        let far_after = format!("{after}\n{}END", "z\n".repeat(10));
        let far = compare_text(Some(&far_before), Some(&far_after), 100);
        assert_eq!(
            far.hunks
                .iter()
                .map(|h| (h.old_start, h.old_lines, h.new_start, h.new_lines))
                .collect::<Vec<_>>(),
            vec![(1, 13, 1, 14), (18, 4, 19, 4)]
        );
    }

    #[test]
    fn treats_missing_sides_and_unterminated_lines_like_the_source() {
        let created = compare_text(None, Some("x\ny\n"), 100);
        assert_eq!((created.added, created.deleted), (2, 0));
        assert_eq!(
            (created.hunks[0].old_start, created.hunks[0].old_lines),
            (1, 0)
        );
        assert_eq!(compare_text(Some("x\n"), None, 100).deleted, 1);
        assert_eq!(
            compare_text(Some("last"), Some("last\nadded"), 100).added,
            1
        );
        assert_eq!(
            compare_text(Some("same\n"), Some("same\n"), 100),
            Comparison {
                hunks: vec![],
                coarse: false,
                added: 0,
                deleted: 0
            }
        );
        assert_eq!(
            compare_text(None, None, 100),
            Comparison {
                hunks: vec![],
                coarse: false,
                added: 0,
                deleted: 0
            }
        );
    }
    #[test]
    fn degrades_large_comparisons_to_whole_file_replacement_on_timeout() {
        let before = (0..4000)
            .map(|index| format!("old {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let after = (0..4000)
            .map(|index| format!("new {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let result = compare_text(Some(&before), Some(&after), 1);
        assert!(result.coarse);
        assert_eq!((result.added, result.deleted), (4000, 4000));
        assert_eq!(result.hunks.len(), 1);
        assert_eq!(result.hunks[0].lines[0], "-old 0");
        assert_eq!(result.hunks[0].lines.last().unwrap(), "+new 3999");
    }
}
