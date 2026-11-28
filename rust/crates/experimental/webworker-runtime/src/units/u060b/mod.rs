//! Node compatibility implementation units for the worker runtime.
//!
//! These modules are platform-neutral Rust ports of the TypeScript built-in
//! module implementations. Browser/JS-specific host access is isolated behind
//! narrow traits in the respective modules.

pub mod async_hooks;
pub mod child_process;
pub mod fs_watch;
pub mod node_path;
