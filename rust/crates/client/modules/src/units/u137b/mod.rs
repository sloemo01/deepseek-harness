//! Native host-side client module composition and serving.

pub mod assets;
pub mod config_projection;
pub mod config_sync;
pub mod host;

pub use assets::*;
pub use config_projection::*;
pub use config_sync::*;
pub use host::*;

// `packages/client/modules/src/types.ts` is a type-only re-export of the boot
// graph contract; in Rust those concrete types live in u137c::manifest and are
// re-exported here for host consumers.
pub use crate::units::u137c::{
    BootManifest, BootModuleRow, BootPluginRow, WebBootBatch, WebBootBatchPhase, WebBootEntry,
    WebBootGraph, WebBootRelease,
};
