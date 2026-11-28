//! Migration unit `u135b`: native trajectory table and inspector.
//!
//! The model/state modules are presentation-free ports of
//! `packages/client/ui-trajectory/src/client/TrajectoryTable.tsx`; `view` is
//! the GPUI-only adapter. Cross-lane interactive actions are narrow local
//! callbacks because host image/watch/selection services are owned elsewhere.

pub mod model;
pub mod state;
pub mod view;

#[cfg(test)]
mod tests;

pub use model::*;
pub use state::{ExpansionToggle, TrajectoryScrollState, TrajectoryTableState};
pub use view::{TrajectoryTableCallbacks, TrajectoryTableView};
