//! Migration unit `u066a`.
//!
//! Source-side Inspector contracts: localized native bottom-panel behavior, CDP bridge
//! capability/rejection rules, DevTools source adaptation, shared wire/service facades,
//! realm identity construction, and reconnecting bridge state machines.

pub mod bottom;
pub mod bridge;
pub mod cdp;
pub mod devtools;
pub mod host_bridge;
pub mod host_controller;
pub mod host_transport;
pub mod realm;
pub mod shared;

pub use bottom::*;
pub use bridge::*;
pub use cdp::*;
pub use devtools::*;
pub use host_bridge::*;
pub use host_controller::*;
pub use host_transport::*;
pub use realm::*;
pub use shared::*;
