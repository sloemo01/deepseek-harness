//! Migration unit `u106b` for `packages/mcp/mcp-client`.
//!
//! Implements the high-level client oracle surface: exact status/probe/OAuth
//! vocabulary, credential-template scanning, fiber status cells, transport
//! construction facts, server-context contribution contracts, the MCP tool
//! bridge, on-demand loading, probing, and explicit OAuth orchestration. Core
//! Cordis/runtime services that belong to other lanes are narrow facades in
//! `tool_runtime` and `server_context` rather than duplicated implementations.

pub mod diagnostic;
pub mod live_agent;
pub mod oauth;
pub mod probe;
pub mod server_context;
pub mod status;
pub mod templates;
pub mod tool_loading;
pub mod tool_runtime;
pub mod tools;
pub mod transport;
pub mod types;

pub use diagnostic::*;
pub use live_agent::*;
pub use oauth::*;
pub use probe::*;
pub use server_context::*;
pub use status::{McpStatusCell, StatusFiber, connection_status_in, register_status_cell};
pub use templates::{assert_template_syntax, credential_refs_in, resolve_template_string};
pub use tool_loading::McpToolLoader;
pub use tool_runtime::*;
pub use tools::*;
pub use transport::*;
pub use types::*;
