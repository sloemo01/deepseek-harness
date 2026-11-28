//! Platform-neutral changed-file navigation behavior shared by the toolbar
//! menu and the wide diff pane.

use std::collections::{HashMap, HashSet};

use crate::units::u044::types::ForgeDiffFile;
use crate::units::u048a::file_tree::{
    ChangedFileNode, changed_file_tree, files_in_tree_order, filter_file_tree, viewed_nodes,
};

/// Viewing choices owned by the changes tab while either navigation surface is hidden.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedFilesState {
    pub query: String,
    pub collapsed: HashMap<String, bool>,
    pub selected: Option<String>,
}

/// Derived data required to draw the navigator.
#[derive(Clone, Debug)]
pub struct ChangedFilesModel {
    pub tree: Vec<ChangedFileNode>,
    pub nodes: Vec<ChangedFileNode>,
    pub order: Vec<ForgeDiffFile>,
    pub done: HashSet<String>,
    pub selected_index: Option<usize>,
}

pub fn changed_files_model(
    files: &[ForgeDiffFile],
    state: &ChangedFilesState,
    viewed: &HashSet<String>,
) -> ChangedFilesModel {
    let tree = changed_file_tree(files);
    let nodes = filter_file_tree(&tree, &state.query);
    let order = files_in_tree_order(&tree);
    let done = viewed_nodes(&tree, viewed);
    let selected_index = order
        .iter()
        .position(|file| Some(file.path.as_str()) == state.selected.as_deref());
    ChangedFilesModel {
        tree,
        nodes,
        order,
        done,
        selected_index,
    }
}

/// Whether a directory row is expanded: filtering always expands, otherwise a
/// directory is open unless explicitly collapsed.
pub fn directory_expanded(node: &ChangedFileNode, state: &ChangedFilesState) -> bool {
    matches!(node, ChangedFileNode::Directory { .. })
        && (state.query.trim() != "" || state.collapsed.get(node.path()) != Some(&true))
}

/// ArrowLeft/ArrowRight disclosure behavior of a directory row. Returns the
/// path to toggle when the key's direction differs from the current state.
pub fn disclosure_key_toggle(
    key: &str,
    directory: bool,
    expanded: bool,
    path: &str,
) -> Option<String> {
    if !directory || !matches!(key, "ArrowLeft" | "ArrowRight") {
        return None;
    }
    ((key == "ArrowRight") != expanded).then(|| path.to_string())
}

/// Alignment chosen for selected-row revelation. The initial mount centers;
/// later changes scroll by the least distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealAlign {
    Center,
    Nearest,
}

/// Compute the scroll top needed to make a row wholly visible, or the current
/// scroll top when it already is. Geometry is expressed in CSS pixels using the
/// same border-box measurements as the DOM implementation.
pub fn reveal_row_scroll(
    container_scroll_top: f32,
    container_top: f32,
    container_client_height: f32,
    row_top: f32,
    row_bottom: f32,
    align: RevealAlign,
) -> f32 {
    let top = container_top;
    let bottom = top + container_client_height;
    if row_top >= top && row_bottom <= bottom {
        return container_scroll_top;
    }
    container_scroll_top
        + if align == RevealAlign::Center {
            (row_top + row_bottom - top - bottom) / 2.0
        } else if row_top < top {
            row_top - top
        } else {
            row_bottom - bottom
        }
}

/// Query changes reset row scrolling to the top; identical queries preserve it.
pub fn scroll_after_query_change(previous: &str, next: &str, scroll_top: f32) -> f32 {
    if previous == next { scroll_top } else { 0.0 }
}

/// State of the toolbar menu entry.
#[derive(Clone, Debug, Default)]
pub struct ChangedFilesMenuModel {
    pub open: bool,
}

impl ChangedFilesMenuModel {
    pub fn shown(&self, visible: bool) -> bool {
        visible && self.open
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Display label of the toolbar entry.
pub fn changed_files_trigger_label(
    loading: bool,
    count: usize,
    loading_label: impl FnOnce() -> String,
    count_label: impl FnOnce(usize) -> String,
) -> String {
    if loading {
        loading_label()
    } else {
        count_label(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_row_does_not_scroll() {
        assert_eq!(
            reveal_row_scroll(20.0, 10.0, 100.0, 20.0, 80.0, RevealAlign::Nearest),
            20.0
        );
    }

    #[test]
    fn center_and_nearest_offsets_match_dom_formula() {
        assert_eq!(
            reveal_row_scroll(20.0, 10.0, 100.0, 150.0, 180.0, RevealAlign::Center),
            80.0
        );
        assert_eq!(
            reveal_row_scroll(20.0, 10.0, 100.0, 150.0, 180.0, RevealAlign::Nearest),
            90.0
        );
        assert_eq!(
            reveal_row_scroll(20.0, 10.0, 100.0, 0.0, 20.0, RevealAlign::Nearest),
            10.0
        );
    }

    #[test]
    fn disclosure_keys_only_toggle_on_state_change() {
        assert_eq!(
            disclosure_key_toggle("ArrowRight", true, false, "x").as_deref(),
            Some("x")
        );
        assert_eq!(disclosure_key_toggle("ArrowRight", true, true, "x"), None);
        assert_eq!(
            disclosure_key_toggle("ArrowLeft", true, true, "x").as_deref(),
            Some("x")
        );
        assert_eq!(disclosure_key_toggle("Escape", true, false, "x"), None);
    }
}
