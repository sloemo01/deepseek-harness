//! Rust implementation of the forge client's changes-view state, review
//! threads, viewed marks, status derivations, highlighting, lens filtering,
//! review-page lists, and lifecycle glyphs (`u050c`).
//!
//! Platform-neutral logic mirrors the TypeScript oracle exactly; GPUI-specific
//! rendering is isolated in `glyphs` so a future browser UI can reuse the rest.

pub mod changes_store;
pub mod glyphs;
pub mod highlight_context;
pub mod host_viewed;
pub mod lens_filter;
pub mod review;
pub mod review_lists;
pub mod review_threads;
pub mod status;
pub mod thread_state;
pub mod viewed_files;
