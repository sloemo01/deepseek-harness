//! Core Computer Use protocol, validation, coordinate mapping and consent state.
//!
//! This unit owns the provider-neutral backend behavior of
//! `packages/experimental/cua/src` (except the browser permission panel, which is
//! unit u045a). The API is intentionally independent of Cordis so platform helpers,
//! tool registration, MCP and tests can share exactly one contract.

mod coordinates;
mod operation;
mod permission;
mod types;

pub use coordinates::*;
pub use operation::*;
pub use permission::*;
pub use types::*;
