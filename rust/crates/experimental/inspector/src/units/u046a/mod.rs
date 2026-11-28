//! Migration unit `u046a`.
//!
//! Shared Inspector wire vocabulary and exact protocol validation. This unit owns the
//! realm-neutral CDP data model, opaque cross-boundary identities, source/query frame
//! codecs, Cordis snapshot semantics and projections, and the streaming SSE parser used
//! by both Host and Client inspection paths.

pub mod cdp;
pub mod cordis;
pub mod ids;
pub mod json;
pub mod network;
pub mod protocol;
pub mod validation;

pub use cdp::*;
pub use cordis::*;
pub use ids::*;
pub use json::*;
pub use network::*;
pub use protocol::*;
pub use validation::*;
