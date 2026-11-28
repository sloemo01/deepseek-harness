//! Native keyboard-shortcut protocol, persistence, registration, and dispatch.
//!
//! This unit ports `packages/client/shortcuts`: physical-key normalization and
//! presentation, versioned preference documents, conflict-aware editing,
//! revision-checked single-writer persistence, fixed input reservations, native
//! desktop input envelopes, and synchronous command dispatch.

pub mod binding;
pub mod configuration;
pub mod native;
pub mod persistence;
pub mod registry;
pub mod types;

pub use binding::*;
pub use configuration::*;
pub use native::*;
pub use persistence::*;
pub use registry::*;
pub use types::*;

/// Fixed shortcut sequence timing synced from Host configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutsConfig {
    /// Maximum interval between independent Escape presses for stopping a reply.
    /// Host schema default: 500 ms; upper bound remains the browser timer limit.
    pub stop_sequence_ms: u32,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            stop_sequence_ms: 500,
        }
    }
}
