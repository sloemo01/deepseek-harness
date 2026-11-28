//! Files sidebar controller: tab identity, expansion, selection and geometry.

use std::collections::BTreeSet;

use super::model::{
    DEFAULT_NAVIGATOR_WIDTH, FilesResource, WorkspaceEntry, parse_files_resource, tree_rows,
};

/// Pane state shared between the native tree, search field, context commands
/// and persistence checkpoints.
#[derive(Clone, Debug, PartialEq)]
pub struct FilesPaneState {
    pub open: bool,
    pub width: f32,
    pub expanded: BTreeSet<String>,
    pub selected: Option<String>,
    pub active: Option<String>,
    pub query: String,
    pub search_visible: bool,
    pub replace_visible: bool,
    pub search_case_sensitive: bool,
    pub search_whole_word: bool,
    pub search_regex: bool,
}

impl Default for FilesPaneState {
    fn default() -> Self {
        Self {
            open: true,
            width: DEFAULT_NAVIGATOR_WIDTH,
            expanded: BTreeSet::new(),
            selected: None,
            active: None,
            query: String::new(),
            search_visible: false,
            replace_visible: false,
            search_case_sensitive: false,
            search_whole_word: false,
            search_regex: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesTabIdentity {
    pub id: String,
    pub resource: FilesResource,
    pub pinned: bool,
    pub occurrence: u64,
}

/// Deep identity behavior: same input yields the same occurrence while explicit
/// content can isolate identity for pinned duplicate tabs.
pub fn files_tab_id(resource_path: Option<&str>, content_key: Option<&str>) -> String {
    match parse_files_resource(resource_path) {
        FilesResource::File(path) => format!("files:{path}:{}", content_key.unwrap_or("")),
        FilesResource::FilesRoot => "files:".into(),
        FilesResource::WorkspaceHome => "files".into(),
    }
}

/// Stateful controller whose methods mirror the service-facing behavior. Host
/// directory watching and asynchronous search providers are intentionally
/// capability seams: their results are fed in as `WorkspaceEntry` values.
pub struct FilesController {
    entries: Vec<WorkspaceEntry>,
    state: FilesPaneState,
}

impl FilesController {
    pub fn new(entries: Vec<WorkspaceEntry>) -> Self {
        Self {
            entries,
            state: FilesPaneState::default(),
        }
    }

    pub fn state(&self) -> &FilesPaneState {
        &self.state
    }
    pub fn entries(&self) -> &[WorkspaceEntry] {
        &self.entries
    }
    pub fn replace_entries(&mut self, entries: Vec<WorkspaceEntry>) {
        let valid: BTreeSet<_> = entries.iter().map(|entry| entry.path.clone()).collect();
        self.entries = entries;
        self.state.expanded.retain(|path| valid.contains(path));
        if self
            .state
            .selected
            .as_ref()
            .is_some_and(|path| !valid.contains(path))
        {
            self.state.selected = None;
        }
    }

    pub fn toggle(&mut self, path: &str) {
        if !self.state.expanded.remove(path) {
            self.state.expanded.insert(path.into());
        }
    }
    pub fn expand(&mut self, path: &str) {
        self.state.expanded.insert(path.into());
    }
    pub fn collapse(&mut self, path: &str) {
        self.state.expanded.remove(path);
        let prefix = format!("{path}/");
        self.state
            .expanded
            .retain(|item| !item.starts_with(&prefix));
    }
    pub fn select(&mut self, path: &str) {
        self.state.selected = Some(path.into());
        for ancestor in super::model::ancestors_to_expand(path) {
            self.state.expanded.insert(ancestor);
        }
    }
    pub fn clear_selection(&mut self) {
        self.state.selected = None;
    }
    pub fn resize(&mut self, width: f32) {
        self.state.width = width.max(super::model::MIN_NAVIGATOR_WIDTH);
    }
    pub fn set_open(&mut self, open: bool) {
        self.state.open = open;
    }
    pub fn set_query(&mut self, query: &str) {
        self.state.query = query.into();
        self.state.search_visible = !query.is_empty();
    }

    pub fn rows(&self) -> Vec<super::model::TreeRow> {
        tree_rows(
            &self.entries,
            &self.state.expanded,
            self.state.selected.as_deref(),
        )
    }

    pub fn visible_files(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == super::model::EntryKind::File)
            .map(|entry| entry.path.clone())
            .collect()
    }
}

/// Next occurrence used by Close and opening an already-open file.
pub fn next_occurrence(open_tabs: &[(String, u64)], id: &str, current: u64) -> Option<u64> {
    let occurrences: Vec<u64> = open_tabs
        .iter()
        .filter(|(tab_id, _)| tab_id == id)
        .map(|(_, occurrence)| *occurrence)
        .collect();
    if occurrences.len() <= 1 {
        return None;
    }
    occurrences
        .iter()
        .copied()
        .find(|value| *value != current)
        .or(Some(occurrences[0]))
}

/// Dirty files use their configured title, clean files use their basename.
pub fn file_tab_title(path: &str, dirty: bool, dirty_title: &str) -> String {
    if dirty {
        return dirty_title.into();
    }
    path.rsplit('/').next().unwrap_or(path).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_expands_reveal_and_prunes_missing_entries() {
        let entries = vec![
            WorkspaceEntry {
                path: "src".into(),
                name: "src".into(),
                kind: super::super::model::EntryKind::Directory,
            },
            WorkspaceEntry {
                path: "src/lib.rs".into(),
                name: "lib.rs".into(),
                kind: super::super::model::EntryKind::File,
            },
        ];
        let mut controller = FilesController::new(entries);
        controller.select("src/lib.rs");
        assert!(controller.state().expanded.contains("src"));
        controller.replace_entries(Vec::new());
        assert!(controller.state().expanded.is_empty());
        assert_eq!(controller.state().selected, None);
    }

    #[test]
    fn occurrence_cycle_uses_other_tab() {
        assert_eq!(
            next_occurrence(&[("x".into(), 1), ("x".into(), 2)], "x", 1),
            Some(2)
        );
        assert_eq!(next_occurrence(&[("x".into(), 1)], "x", 1), None);
    }
}
