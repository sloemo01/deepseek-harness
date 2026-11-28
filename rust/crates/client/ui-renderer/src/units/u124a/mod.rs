//! Migration unit `u124a` for `packages/client/ui-renderer`.
//!
//! Native slot/render machinery. The browser implementation is a React
//! renderer; this unit keeps the externally visible composition contract —
//! declaration-owned child authorization, scoped entries, priority and
//! shadowing, chain selection, stable snapshots, transactional disposal,
//! boot-once renderer/locale installation, and fail-loud stale authorization —
//! while render products are native GPUI elements.

pub mod registry;
pub mod renderer;
pub mod store;
pub mod types;

pub use registry::{Registration, SlotRegistry};
pub use renderer::{RenderContext, RenderedSlot, SlotRenderer};
pub use store::{Observable, SnapshotStore};
pub use types::*;
