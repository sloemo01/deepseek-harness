//! Native client-side module system: wire manifest validation, lazy module
//! arrival/materialization, entry reconciliation, release gating, and synced config.

pub mod client_index;
pub mod entries;
pub mod entry_lifecycle;
pub mod main_realm;
pub mod manifest;
pub mod notify;
pub mod release_change;
pub mod synced_config;
pub mod system;

pub use client_index::*;
pub use entries::*;
pub use entry_lifecycle::*;
pub use main_realm::*;
pub use manifest::*;
pub use notify::*;
pub use release_change::*;
pub use synced_config::*;
pub use system::*;
