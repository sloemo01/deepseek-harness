//! Migration unit `u047c`.
//!
//! Worker-side realm lifecycle, Client Runtime/Console/Source adapters, Host inspector
//! bridge/debugger projection, and the connection-local CDP dispatcher. Native engine and
//! endpoint transports are narrow documented facades because those concrete lanes are
//! independently owned.

pub mod cdp_session;
pub mod client_realm;
pub mod client_runtime;
pub mod client_sources;
pub mod client_values;
pub mod host_bridge;
pub mod host_debugger;
pub mod realm_model;
pub mod server;

pub use cdp_session::*;
pub use client_realm::*;
pub use client_runtime::*;
pub use client_sources::*;
pub use client_values::*;
pub use host_bridge::*;
pub use host_debugger::*;
pub use realm_model::*;
pub use server::*;
