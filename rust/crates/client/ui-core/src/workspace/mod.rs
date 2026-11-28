//! Workspace/session navigation, ordering, tree, search, and browser feed
//! projection view models.

pub mod browser;
pub mod model;
pub mod navigation;
pub mod path_suffix;
pub mod recent_views;
pub mod shortcuts;
pub mod stores;
pub mod text_search;
pub mod tree;

pub use browser::*;
