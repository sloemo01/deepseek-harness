//! Native Rust implementation of `packages/client/ui-workspace` unit `u163a`.
//!
//! The unit is split into controller-independent behavior (tree/search/order,
//! persisted viewing state, navigation policy), exact localization, and the
//! GPUI browser/picker presentation. Integration crates can consume the data
//! behavior without constructing a view.

pub mod controller;
pub mod locales;
pub mod model;
pub mod navigation;
pub mod path_suffix;
pub mod recent_views;
pub mod session_actions;
pub mod shortcuts;
pub mod stores;
pub mod text_search;
pub mod tree;
pub mod view;

pub use controller::*;
pub use locales::{WorkspaceCopy, workspace_copy};
pub use model::*;
pub use navigation::*;
pub use path_suffix::distinguishing_path_suffixes;
pub use recent_views::RecentSessionViews;
pub use session_actions::*;
pub use shortcuts::*;
pub use stores::*;
pub use tree::*;
pub use view::*;
