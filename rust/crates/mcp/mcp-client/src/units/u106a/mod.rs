//! Migration unit `u106a` for `packages/mcp/mcp-client`.
//!
//! Native host-side MCP bridge primitives: exact configuration validation and
//! defaults, credential-template syntax/substitution, secret redaction and
//! error taxonomy, deterministic public tool naming, on-demand catalog copy,
//! probe/status wire vocabulary, and panic-contained status publication. The
//! JSON-RPC transport/generation integration attaches these primitives to the
//! native MCP protocol implementation during domain integration.

pub mod config;
pub mod content;
pub mod diagnostic;
pub mod reconnect;
pub mod status;
pub mod stdio_rpc;
pub mod streamable_http;
pub mod templates;
pub mod tools;
pub mod types;

pub use config::{
    Config, DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH, DEFAULT_CLOSE_TIMEOUT_MS,
    DEFAULT_MAX_INSTRUCTION_BYTES, DEFAULT_OAUTH_AUTHORIZATION_TIMEOUT_MS,
    DEFAULT_OAUTH_REQUEST_TIMEOUT_MS, DEFAULT_TOOL_CALL_TIMEOUT_MS, MAX_TIMER_DELAY_MS,
    McpOAuthConfig, McpToolLoading, RECONNECT_DEFAULTS, ReconnectConfig, ResolvedReconnectPolicy,
    StdioConfig, StreamableHttpConfig, has_oauth_with_authorization_header,
    resolve_reconnect_policy, valid_server_name,
};
pub use content::{
    canonical_base64_shape, extract_text, image_diagnostic, project_content_text,
    supported_image_media_type,
};
pub use diagnostic::{
    McpLocalError, McpLocalErrorCode, McpToolError, McpToolErrorCode, REDACTED, describe_error,
    mcp_request_error, redact_secrets,
};
pub use reconnect::{ReconnectDecision, decide_reconnect, retry_action};
pub use status::McpStatusCell;
pub use stdio_rpc::{JsonRpcErrorResponse, JsonRpcFailure, StdioJsonRpc, StdioMcpConnection};
pub use streamable_http::{
    StreamableHttpFailure, StreamableHttpMcpConnection, StreamableHttpTransport, response_from_sse,
};
pub use templates::{
    assert_template_syntax, credential_refs_in, missing_template_value, resolve_template_string,
};
pub use tools::{
    HASH_LENGTH, LOADER_RAW_NAME, MAX_PUBLIC_NAME_LENGTH, McpToolCatalog, catalog_summary,
    load_result_message, public_tool_name, validate_load_request,
};
pub use types::*;
