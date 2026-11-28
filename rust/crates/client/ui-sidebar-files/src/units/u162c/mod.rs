//! Migration unit `u162c`: files-sidebar search rules, state, and tree projections.

pub mod cancellation;
pub mod search_rules;
pub mod search_tree;
pub mod search_workspace;
pub mod store;
pub mod workspace_tree;

pub use cancellation::CancellationToken;
pub use search_rules::{
    AddRuleResult, ChangedWorkspaceSearchPreferences, DEFAULT_EXCLUDED_PATHS, ExclusionRule,
    RuleInvalidReason, RulePathResult, WorkspaceSearchPreferences, WorkspaceSearchPreferencesPatch,
    add_rule, changed_search_preferences, default_rules, default_search_preferences, enabled_paths,
    is_default_rules, is_hidden_entry, normalize_rule_path, read_search_preferences, remove_rule,
    set_rule_enabled,
};
pub use search_tree::{SearchMatch, build_search_tree, match_ranges};
pub use search_workspace::{
    SearchWorkspace, WorkspaceFilesSearchRemote, WorkspaceSearchAnswer, WorkspaceSearchRequest,
    create_search,
};
pub use store::{
    DEFAULT_NAVIGATOR_WIDTH, DirLevel, FilesPaneState, FilesSearchResult, FilesSearchState,
    FilesState, FilesStore, FilesStoreFactory, FilesTreeState, LevelState, NAVIGATOR_MINIMUM,
    NavigatorGeometry, PREVIEW_MINIMUM, PUSH_FROM, PUSH_MARGINS, PaneId, ROW_REMAINDER,
    RemoteFailure, RemoteResult, SessionId, TabId, TreeFileAncestor, TreeFileLocation,
    WorkspaceDirectoryEntry, WorkspaceEntryType, child_path, create_files_store,
    files_shallow_equal, locate_file, navigator_geometry, relative_file_of, under_root,
    windows_root,
};
pub use workspace_tree::{
    TranslateSidebarFiles, TreeDirectoryState, TreeEntry, TreeEntryKind, TreeEntryMeta,
    TreeOmitted, failure_line, parent_of, search_directories, tree_root_of, workspace_directories,
    workspace_entries,
};
