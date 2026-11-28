//! Leptos presentation adapters for the browser product surface.
//!
//! Components in this crate render neutral view models and invoke caller-owned
//! callbacks. They do not open transports, query controllers, or interpret raw
//! HTML as markup.

pub mod composer;
pub mod conversation;
pub mod workspace;
