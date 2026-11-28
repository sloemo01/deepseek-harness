//! Leptos browser presentation adapters for DeepSeek Harness.
//!
//! Components in this crate render neutral view models and invoke caller-owned
//! callbacks. Product state, transport, persistence, and controller knowledge
//! stay outside it; raw HTML is never interpreted as markup.

pub mod composer;
pub mod conversation;
pub mod markdown;
pub mod platform;
pub mod primitives;
pub mod shell;
pub mod workspace;
