//! Migration unit `u067c`: changes-view logic, review-page state, slot contracts, and small
//! platform-neutral/native adapters of the forge client.

pub mod code_selection;
pub mod file_tree;
pub mod forge_copy;
pub mod format;
pub mod host_stream;
pub mod menu_search;
pub mod plugin;
pub mod review_labels;
pub mod review_nav;
pub mod review_render;
pub mod review_store;
pub mod section_reach;
pub mod session_list;
pub mod slots;
pub mod toolbar_fold;
pub mod worktree_settings_form;

pub use file_tree::{
    ChangedFileNode, changed_file_tree, files_in_tree_order, filter_file_tree, viewed_nodes,
};
