//! Migration unit `u047b`.
//!
//! Shared Inspector realm backend contracts, Client source-catalog wire codecs,
//! consumer-neutral Cordis tree validation, live-object registry semantics, and the
//! Debugger CDP projection/script routing algorithms owned by this migration slice.

pub mod cordis_model;
pub mod debugger_projection;
pub mod debugger_types;
pub mod object_registry;
pub mod realm;
pub mod sources;

pub use cordis_model::*;
pub use debugger_projection::*;
pub use debugger_types::*;
pub use object_registry::*;
pub use realm::*;
pub use sources::*;
