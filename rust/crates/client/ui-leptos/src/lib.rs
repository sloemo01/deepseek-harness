//! Leptos browser presentation adapters for DeepSeek Harness.
//!
//! This crate contains replaceable DOM rendering adapters only. Product state,
//! transport, persistence, and controller knowledge stay outside it.

pub mod markdown;
pub mod platform;
pub mod primitives;
pub mod shell;
