//! Host-side LiveShare enforcement and owner-tunnel supervision.
//!
//! This unit ports `host/fork-enforcement.ts` and `host/tunnel-supervision.ts`.
//! Cross-lane product services are represented by narrow facades inside the modules; their
//! integration contracts are documented at the facade definitions.

pub mod controller;
pub mod cordis_events;
pub mod fork_enforcement;
pub mod live_lookup;
pub mod tunnel_supervision;

pub use controller::{CoreSessionLookup, CoreSessionTitleLookup};
pub use cordis_events::*;
pub use fork_enforcement::*;
pub use live_lookup::*;
pub use tunnel_supervision::*;
