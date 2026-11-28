//! Browser- and desktop-neutral conversation workspace view models.
//!
//! This crate deliberately depends only on serde data types. Transport,
//! rendering, GPUI, DOM, Tokio, persistence, and Host controller details stay
//! behind adapter crates.

pub mod composer;
pub mod conversation;
pub mod workspace;
