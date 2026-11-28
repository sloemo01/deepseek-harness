//! Native connection protocol, trust fence, RPC envelopes, and recovery controller.

pub mod controller;
pub mod rpc;
pub mod trust;

pub use controller::*;
pub use rpc::*;
pub use trust::*;

/// Route prefix owning every API request (`/api` and `/api/<anything>`).
pub const API_PATH: &str = "/api";
/// Launch-token exchange route for API clients.
pub const CONNECT_PATH: &str = "/connect";
