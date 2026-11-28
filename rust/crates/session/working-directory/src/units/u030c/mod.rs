//! Migration unit `u030c`: Session working directories, durable changes, and
//! model context — the native Rust port of `packages/session/working-directory`.
//!
//! - [`error`]: `WorkingDirectoryError` codes and the `HarnessError` base shape.
//! - [`cancel`]: `AbortSignal` analogue carrying the exact abort reason.
//! - [`facades`]: narrow cross-lane facades (`fs`, core Agent/Session) consumed
//!   by the service; each is documented for the integrator that adapts it.
//! - [`projection`]: the `workingDirectory` projection fold this package owns,
//!   including its registered schema and state version 3.
//! - [`service`]: `WorkingDirectoryService` — `get`/`ensure`/`set`, per-session
//!   serialization, the `working-directory/access` waterfall, disposal drain,
//!   and system-prompt reconciliation.

pub mod cancel;
pub mod error;
pub mod facades;
pub mod live;
pub mod projection;
pub mod service;

pub use cancel::*;
pub use error::*;
pub use facades::*;
pub use live::*;
pub use projection::*;
pub use service::*;

#[cfg(test)]
mod tests;
