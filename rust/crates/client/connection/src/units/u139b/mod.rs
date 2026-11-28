//! Native client-side Connection composition, RPC caller, recovery loop, and sockets.
//!
//! Cross-lane integration note: JavaScript `AbortSignal` and Fetch/WebSocket
//! browser globals have no native ambient equivalent. This unit owns narrow
//! facades for cancellation and carrier hooks; shells inject the production
//! transport or use the reqwest/tungstenite adapters exported here.

pub mod api;
pub mod connection;
pub mod random_uuid;
pub mod rpc;
pub mod service;
pub mod signal;
pub mod socket;

pub use api::*;
pub use connection::*;
pub use random_uuid::*;
pub use rpc::*;
pub use service::*;
pub use signal::*;
pub use socket::*;
