//! Files navigator state, search rules, tree synthesis and navigator geometry.

use std::collections::{BTreeMap, BTreeSet};

use dsh_ui_prelude::serde::{Deserialize, Serialize};

pub const DEFAULT_NAVIGATOR_WIDTH: f32 = 260.0;
pub const PUSH_FROM: f32 = 560.0;
pub const MIN_NAVIGATOR_WIDTH: f32 = 180.0;
pub const MIN_PREVIEW_WIDTH: f32 = 320.0;
pub const REST_WIDTH: f32 = 120.0;
pub const FILE_KIND: &str = "file";
pub const FILES_KIND: &str = "files";
pub const FILES_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-files";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Directory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
}

/// Host-provided search exclusion paths, in priority order.
pub fn default_exclude_paths() -> &'static [&'static str] {
    &[
        ".git",
        ".hg",
        ".next",
        ".pnpm-store",
        ".svn",
        ".turbo",
        ".yarn",
        "build",
        "coverage",
        "dist",
        "node_modules",
        ".DS_Store",
        ".Spotlight-V100",
        ".Trashes",
        ".fseventsd",
        "Thumbs.db",
        "desktop.ini",
        "$RECYCLE.BIN",
        "System Volume Information",
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchRuleError {
    Empty,
    Nul,
    Absolute,
    Parent,
    Glob,
}

/// Validate one manually configured search exclusion exactly like the oracle.
pub fn validate_search_rule(path: &str) -> Result<(), SearchRuleError> {
    let normalized = path.replace('\\', "/");
    if normalized.is_empty() {
        return Err(SearchRuleError::Empty);
    }
    if normalized.contains('\0') {
        return Err(SearchRuleError::Nul);
    }
    if normalized.starts_with('/') || normalized.chars().nth(1) == Some(':') {
        return Err(SearchRuleError::Absolute);
    }
    if normalized.split('/').any(|part| part == "..") {
        return Err(SearchRuleError::Parent);
    }
    if normalized
        .bytes()
        .any(|byte| matches!(byte, b'*' | b'?' | b'[' | b']' | b'{' | b'}'))
    {
        return Err(SearchRuleError::Glob);
    }
    Ok(())
}

/// Match a segment path against one exclusion. Separators are normalized and
/// leading slash stripping is intentionally case sensitive.
pub fn matches_search_rule(rule: &str, path: &str) -> bool {
    let rule = rule.trim_matches('/').replace('\\', "/");
    let path = path.trim_start_matches('/').replace('\\', "/");
    path == rule
        || path.ends_with(&format!("/{rule}"))
        || path.starts_with(&format!("{rule}/"))
        || path.contains(&format!("/{rule}/"))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchPreferences {
    pub exclude_paths: Vec<String>,
    pub respect_ignore_files: bool,
}

impl SearchPreferences {
    pub fn effective_exclude_paths(&self) -> Vec<String> {
        let mut paths = self.exclude_paths.clone();
        if self.respect_ignore_files {
            paths.extend(default_exclude_paths().iter().map(|path| (*path).into()));
        }
        paths
    }

    pub fn excluded(&self, path: &str) -> bool {
        self.effective_exclude_paths()
            .iter()
            .any(|rule| validate_search_rule(rule).is_ok() && matches_search_rule(rule, path))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchRange {
    pub start: usize,
    pub length: usize,
}

/// Case-insensitive contiguous query highlight ranges over UTF-8 byte offsets.
pub fn match_ranges(text: &str, query: &str) -> Vec<MatchRange> {
    if query.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    let query = query.to_lowercase();
    let mut out = Vec::new();
    let mut cursor = 0;
    while let Some(at) = lower[cursor..].find(&query) {
        let start = cursor + at;
        out.push(MatchRange {
            start,
            length: query.len(),
        });
        cursor = start + query.len().max(1);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchTreeNode {
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
    pub depth: usize,
    pub match_ranges: Vec<MatchRange>,
    pub children: Vec<SearchTreeNode>,
}

/// Build the compact search tree. Ancestor levels are synthesized even when
/// the result stream only reports files, and a terminal file never nests under
/// another file.
pub fn build_search_tree(root: &str, entries: &[String], query: &str) -> SearchTreeNode {
    let root = root.trim_end_matches('/');
    let mut node = SearchTreeNode {
        path: root.into(),
        name: root.rsplit('/').next().unwrap_or(root).into(),
        kind: EntryKind::Directory,
        depth: 0,
        match_ranges: Vec::new(),
        children: Vec::new(),
    };
    for entry in entries
        .iter()
        .map(|value| value.trim_end_matches('/'))
        .filter(|value| !value.is_empty())
    {
        let relative = entry.strip_prefix(&format!("{root}/")).unwrap_or(entry);
        insert_search_path(&mut node, root, relative, query, 0);
    }
    sort_search_tree(&mut node);
    node
}

fn insert_search_path(
    parent: &mut SearchTreeNode,
    root: &str,
    path: &str,
    query: &str,
    depth: usize,
) {
    let Some((head, tail)) = path.split_once('/') else {
        let full = format!("{root}/{path}");
        if !parent.children.iter().any(|child| child.path == full) {
            parent.children.push(SearchTreeNode {
                path: full,
                name: path.into(),
                kind: EntryKind::File,
                depth: depth + 1,
                match_ranges: match_ranges(path, query),
                children: Vec::new(),
            });
        }
        return;
    };
    let prefix = format!("{root}/{head}");
    let position = parent
        .children
        .iter()
        .position(|child| child.path == prefix)
        .unwrap_or_else(|| {
            parent.children.push(SearchTreeNode {
                path: prefix.clone(),
                name: head.into(),
                kind: EntryKind::Directory,
                depth: depth + 1,
                match_ranges: match_ranges(head, query),
                children: Vec::new(),
            });
            parent.children.len() - 1
        });
    insert_search_path(
        &mut parent.children[position],
        &prefix,
        tail,
        query,
        depth + 1,
    );
}

fn sort_search_tree(node: &mut SearchTreeNode) {
    node.children.sort_by(|a, b| {
        (a.kind == EntryKind::File)
            .cmp(&(b.kind == EntryKind::File))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    for child in &mut node.children {
        sort_search_tree(child)
    }
}

/// Synchronous flat rows for one expandable workspace directory tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
    pub depth: usize,
    pub expanded: bool,
    pub selected: bool,
    pub active: bool,
}

pub fn tree_rows(
    entries: &[WorkspaceEntry],
    expanded: &BTreeSet<String>,
    selected: Option<&str>,
) -> Vec<TreeRow> {
    let mut by_parent: BTreeMap<String, Vec<&WorkspaceEntry>> = BTreeMap::new();
    for entry in entries {
        let parent = entry
            .path
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent)
            .to_owned();
        by_parent.entry(parent).or_default().push(entry);
    }
    for values in by_parent.values_mut() {
        values.sort_by(|a, b| {
            (a.kind == EntryKind::File)
                .cmp(&(b.kind == EntryKind::File))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    let roots: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry
                .path
                .rsplit_once('/')
                .is_none_or(|(parent, _)| parent.is_empty())
        })
        .collect();
    let mut out = Vec::new();
    fn visit(
        entry: &WorkspaceEntry,
        depth: usize,
        expanded: &BTreeSet<String>,
        selected: Option<&str>,
        by_parent: &BTreeMap<String, Vec<&WorkspaceEntry>>,
        out: &mut Vec<TreeRow>,
    ) {
        let is_expanded = expanded.contains(&entry.path);
        out.push(TreeRow {
            path: entry.path.clone(),
            name: entry.name.clone(),
            kind: entry.kind,
            depth,
            expanded: is_expanded,
            selected: selected == Some(entry.path.as_str()),
            active: false,
        });
        if entry.kind == EntryKind::Directory && is_expanded {
            if let Some(children) = by_parent.get(&entry.path) {
                for child in children {
                    visit(child, depth + 1, expanded, selected, by_parent, out)
                }
            }
        }
    }
    for root in roots {
        visit(root, 0, expanded, selected, &by_parent, &mut out)
    }
    out
}

/// Sibling identity ordering used by expand-all and restore.
pub fn sibling_paths(entries: &[WorkspaceEntry], parent: &str) -> Vec<String> {
    let mut children: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry
                .path
                .rsplit_once('/')
                .map_or(false, |(p, _)| p == parent)
        })
        .collect();
    children.sort_by(|a, b| {
        (a.kind == EntryKind::File)
            .cmp(&(b.kind == EntryKind::File))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    children
        .into_iter()
        .map(|entry| entry.path.clone())
        .collect()
}

/// True when opening `target` requires expanding all ancestors and target itself.
pub fn ancestors_to_expand(path: &str) -> Vec<String> {
    let mut parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let mut out = Vec::new();
    let mut current = String::new();
    while parts.len() > 1 {
        if let Some(part) = parts.first() {
            if !current.is_empty() {
                current.push('/')
            }
            current.push_str(part);
            out.push(current.clone());
        }
        parts.remove(0);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavigatorGeometry {
    pub navigator_width: f32,
    pub preview_width: f32,
    pub side_by_side: bool,
}

/// Full-window equation: navigator + preview (+ rest when side-by-side) = width.
pub fn navigator_geometry(container_width: f32, navigator_width: f32) -> NavigatorGeometry {
    let side_by_side = container_width >= PUSH_FROM;
    let navigator_width = navigator_width.clamp(
        MIN_NAVIGATOR_WIDTH,
        (container_width - MIN_PREVIEW_WIDTH).max(MIN_NAVIGATOR_WIDTH),
    );
    let rest = if side_by_side { REST_WIDTH } else { 0.0 };
    let preview_width =
        (container_width - navigator_width - rest).max(MIN_PREVIEW_WIDTH.min(container_width));
    NavigatorGeometry {
        navigator_width,
        preview_width,
        side_by_side,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesResource {
    File(String),
    FilesRoot,
    WorkspaceHome,
}

/// Stable resource parser used by tabs, commands and occurrences.
pub fn parse_files_resource(path: Option<&str>) -> FilesResource {
    match path {
        Some(path) if !path.is_empty() => FilesResource::File(path.into()),
        Some(_) => FilesResource::FilesRoot,
        None => FilesResource::WorkspaceHome,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_rules_and_matching_match_oracle() {
        assert!(validate_search_rule("target/debug").is_ok());
        assert_eq!(
            validate_search_rule("/tmp/x"),
            Err(SearchRuleError::Absolute)
        );
        assert_eq!(validate_search_rule("x/../y"), Err(SearchRuleError::Parent));
        assert_eq!(validate_search_rule("*.log"), Err(SearchRuleError::Glob));
        assert!(matches_search_rule(
            "target/debug",
            "src/target/debug/file.rs"
        ));
        let prefs = SearchPreferences {
            exclude_paths: vec!["tmp".into()],
            respect_ignore_files: true,
        };
        assert!(prefs.excluded("tmp/a"));
        assert!(prefs.excluded("crate/node_modules/pkg/index.js"));
    }

    #[test]
    fn synthesized_tree_sorts_and_highlights() {
        let tree = build_search_tree(
            "/w",
            &["/w/src/lib.rs".into(), "/w/readme.md".into()],
            "lib",
        );
        assert_eq!(tree.children[0].name, "src");
        assert_eq!(
            tree.children[0].children[0].match_ranges,
            vec![MatchRange {
                start: 0,
                length: 3
            }]
        );
    }

    #[test]
    fn geometry_uses_constants() {
        let wide = navigator_geometry(1000.0, 260.0);
        assert!(wide.side_by_side);
        assert_eq!(wide.preview_width, 620.0);
        assert!(!navigator_geometry(300.0, 260.0).side_by_side);
    }
}
