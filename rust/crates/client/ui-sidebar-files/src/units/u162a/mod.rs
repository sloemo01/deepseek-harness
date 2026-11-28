//! Migration unit `u162a`: native files sidebar.
//!
//! Implements navigator identity/selection/expansion, exact navigator geometry,
//! workspace tree synthesis, search exclusion validation, highlight ranges,
//! localized copy and a native GPUI navigator body. Host filesystem watching,
//! ignore evaluation and asynchronous search backends are capability seams;
//! externally visible sidebar state and rendering live here in Rust.

pub mod controller;
pub mod locales;
pub mod model;
pub mod view;

pub use controller::{
    FilesController, FilesPaneState, FilesTabIdentity, file_tab_title, files_tab_id,
    next_occurrence,
};
pub use model::{
    DEFAULT_NAVIGATOR_WIDTH, EntryKind, FILE_KIND, FILES_ID, FILES_KIND, FilesResource,
    MIN_NAVIGATOR_WIDTH, MIN_PREVIEW_WIDTH, MatchRange, NavigatorGeometry, PUSH_FROM, REST_WIDTH,
    SearchPreferences, SearchRuleError, SearchTreeNode, TreeRow, WorkspaceEntry,
    ancestors_to_expand, build_search_tree, default_exclude_paths, match_ranges,
    matches_search_rule, navigator_geometry, parse_files_resource, sibling_paths, tree_rows,
    validate_search_rule,
};
pub use view::{FilesNavigatorView, files_copy, occurrence_label};
