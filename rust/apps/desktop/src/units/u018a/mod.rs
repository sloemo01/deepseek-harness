//! Native Desktop runtime primitives, packaging helpers, presentation lifecycles, and
//! shell policy migrated from `apps/desktop` unit `u018a`.
//!
//! Browser/Electron-specific integration points are represented as typed native seams;
//! validation, path selection, serialization, state transitions, copy-sensitive strings,
//! and filesystem behavior stay in this unit.

mod environment;
mod filesystem;
mod ipc;
mod keybindings;
mod packaging;
mod permissions;
mod presentation;
mod scripts;
mod shortcuts;
mod single_instance;
mod updates;

pub use environment::*;
pub use filesystem::*;
pub use ipc::*;
pub use keybindings::*;
pub use packaging::*;
pub use permissions::*;
pub use presentation::*;
pub use scripts::*;
pub use shortcuts::*;
pub use single_instance::*;
pub use updates::*;
