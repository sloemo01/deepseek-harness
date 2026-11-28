//! Search results drawn as a tree, plus UTF-16 highlight ranges.
//!
//! Direct port of `packages/client/ui-sidebar-files/src/client/search-tree.ts`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::store::{
    DirLevel, FilesTreeState, LevelState, WorkspaceDirectoryEntry, WorkspaceEntryType, child_path,
};

/// One entry a search matched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    /// `/`-separated path relative to the workspace root, without leading or trailing `/`.
    pub path: String,
    /// Whether the entry is a file, a directory, or something else.
    #[serde(rename = "type")]
    pub kind: WorkspaceEntryType,
}

fn upsert_child(
    children: &mut BTreeMap<String, Vec<(String, WorkspaceEntryType)>>,
    parent: &str,
    name: &str,
    kind: WorkspaceEntryType,
) {
    let names = children.entry(parent.to_owned()).or_default();
    let at = names.iter().position(|(existing, _)| existing == name);
    match (at, kind) {
        (Some(index), WorkspaceEntryType::Directory) => {
            names[index].1 = WorkspaceEntryType::Directory
        }
        (Some(_), _) => {}
        (None, _) => names.push((name.to_owned(), kind)),
    }
}

/// Draw search results as a fully expanded tree.
///
/// Every directory the results pass through gets a ready level. A level lists
/// the children the results put there, once each, in first-seen order; a name
/// that is an ancestor anywhere is a directory while keeping its first position.
pub fn build_search_tree(root: &str, entries: &[SearchMatch]) -> FilesTreeState {
    let mut children: BTreeMap<String, Vec<(String, WorkspaceEntryType)>> = BTreeMap::new();
    let mut directory_order = vec![root.to_owned()];
    children.insert(root.to_owned(), Vec::new());

    let mut ensure_directory =
        |path: &str,
         children: &mut BTreeMap<String, Vec<(String, WorkspaceEntryType)>>,
         order: &mut Vec<String>| {
            if !children.contains_key(path) {
                children.insert(path.to_owned(), Vec::new());
                order.push(path.to_owned());
            }
        };

    for entry in entries {
        let parts: Vec<&str> = entry.path.split('/').collect();
        let mut parent = root.to_owned();
        for (index, name) in parts.iter().enumerate() {
            let kind = if index + 1 == parts.len() {
                entry.kind
            } else {
                WorkspaceEntryType::Directory
            };
            upsert_child(&mut children, &parent, name, kind);
            parent = child_path(&parent, name);
            if kind == WorkspaceEntryType::Directory {
                ensure_directory(&parent, &mut children, &mut directory_order);
            }
        }
    }

    let mut levels = BTreeMap::new();
    for (path, names) in &children {
        levels.insert(
            path.clone(),
            LevelState::ready(DirLevel {
                entries: names
                    .iter()
                    .map(|(name, kind)| WorkspaceDirectoryEntry {
                        name: name.clone(),
                        kind: *kind,
                        size: None,
                    })
                    .collect(),
                truncated: false,
            }),
        );
    }
    FilesTreeState {
        auto_refresh: false,
        root: root.to_owned(),
        levels,
        expanded: directory_order,
    }
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Unicode simple-case-fold approximation used for literal search matching.
/// Rust exposes full lowercase mappings; when lowercase expands to multiple
/// chars, JavaScript's simple case folding does not use that expansion, so the
/// original char is retained here rather than inventing a multi-char match.
fn simple_fold(ch: char) -> char {
    let mut lower = ch.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(folded), None) => folded,
        _ => ch,
    }
}

fn chars_match_at(name_chars: &[(char, usize)], query_folded: &[char], at: usize) -> Option<usize> {
    if at + query_folded.len() > name_chars.len() {
        return None;
    }
    for (offset, wanted) in query_folded.iter().enumerate() {
        if simple_fold(name_chars[at + offset].0) != *wanted {
            return None;
        }
    }
    let end = if at + query_folded.len() == name_chars.len() {
        name_chars.last().map_or(0, |(_, end)| *end)
    } else {
        name_chars[at + query_folded.len()].1
    };
    Some(end)
}

/// Where the query occurs in one name, for highlighting.
///
/// Ranges are `[start, end)` in UTF-16 code units, exactly as JavaScript string
/// indexes and `matchAll` report them. Matching is literal and non-overlapping.
pub fn match_ranges(name: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut positions = Vec::new();
    let mut utf16_at = 0usize;
    for ch in name.chars() {
        positions.push((ch, utf16_at));
        utf16_at += ch.len_utf16();
    }
    positions.push(('\0', utf16_at));
    positions.pop();
    // Keep one `(char, utf16_start)` per char and compute the total separately.
    let total_utf16 = utf16_len(name);
    let query_folded: Vec<char> = query.chars().map(simple_fold).collect();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + query_folded.len() <= positions.len() {
        let end = if at + query_folded.len() == positions.len() {
            chars_match_at(&positions, &query_folded, at).map(|_| total_utf16)
        } else {
            chars_match_at(&positions, &query_folded, at)
        };
        if let Some(end) = end {
            let start = positions[at].1;
            out.push((start, end));
            // Advance by the number of chars consumed; UTF-16 endpoints carry the width.
            at += query_folded.len();
        } else {
            at += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/work/app";

    fn entry(path: &str, kind: WorkspaceEntryType) -> SearchMatch {
        SearchMatch {
            path: path.into(),
            kind,
        }
    }

    #[test]
    fn search_tree_synthesizes_ancestors_in_first_seen_order() {
        let tree = build_search_tree(
            ROOT,
            &[
                entry("src/search/index.ts", WorkspaceEntryType::File),
                entry("src/search.ts", WorkspaceEntryType::File),
                entry("notes/search.txt", WorkspaceEntryType::File),
            ],
        );
        assert_eq!(
            tree.expanded,
            [
                ROOT,
                "/work/app/src",
                "/work/app/src/search",
                "/work/app/notes"
            ]
        );
        let LevelState::Ready { level, .. } = &tree.levels[ROOT] else {
            panic!("root must be ready")
        };
        assert_eq!(
            level
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["src", "notes"]
        );
    }

    #[test]
    fn ancestor_upgrade_keeps_first_position() {
        let tree = build_search_tree(
            ROOT,
            &[
                entry("x", WorkspaceEntryType::File),
                entry("y", WorkspaceEntryType::File),
                entry("x/z", WorkspaceEntryType::File),
            ],
        );
        let LevelState::Ready { level, .. } = &tree.levels[ROOT] else {
            panic!("root must be ready")
        };
        assert_eq!(level.entries[0].name, "x");
        assert_eq!(level.entries[0].kind, WorkspaceEntryType::Directory);
        assert_eq!(level.entries[1].name, "y");
    }

    #[test]
    fn root_spellings_join_like_the_listed_tree() {
        let windows =
            build_search_tree("C:\\work\\", &[entry("a/b.txt", WorkspaceEntryType::File)]);
        assert_eq!(windows.expanded, ["C:\\work\\", "C:\\work/a"]);
        let posix = build_search_tree("/", &[entry("etc/x", WorkspaceEntryType::File)]);
        assert_eq!(posix.expanded, ["/", "/etc"]);
    }

    #[test]
    fn match_ranges_are_literal_case_insensitive_utf16_ranges() {
        assert_eq!(
            match_ranges("Search-search.SEARCH", "search"),
            [(0, 6), (7, 13), (14, 20)]
        );
        assert_eq!(match_ranges("aaaa", "aa"), [(0, 2), (2, 4)]);
        assert_eq!(match_ranges("a.b(c)*", ".b(c)*"), [(1, 7)]);
        assert_eq!(match_ranges("axb", "."), []);
        assert_eq!(match_ranges("Größe.TXT", "größe"), [(0, 5)]);
        assert_eq!(match_ranges("报告-搜索.md", "搜索"), [(3, 5)]);
        assert_eq!(match_ranges("name", ""), []);
    }
}
