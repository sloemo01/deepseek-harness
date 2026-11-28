//! Rust/WASM browser client for DeepSeek Harness.
//!
//! The browser product mounts the Leptos composition root in `webclient`.
//! Legacy generated migration units remain in the source tree for migration
//! evidence, but they are not linked into the browser client because their
//! native boot adapter depends on GPUI.

#[cfg(target_arch = "wasm32")]
pub mod webclient;

#[cfg(all(not(target_arch = "wasm32"), feature = "native-boot"))]
pub mod units;
pub mod webclient;
