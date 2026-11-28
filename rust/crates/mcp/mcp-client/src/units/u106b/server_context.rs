//! Server-contributed MCP resources, literal instructions, and on-demand catalogs.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use super::tool_runtime::{ScopeKey, ToolExecution};

/// One supported resource operation, with server-owned cursors and URIs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpResourceRequest {
    List { cursor: Option<String> },
    ListTemplates { cursor: Option<String> },
    Read { uri: String },
}

impl McpResourceRequest {
    pub fn method(&self) -> &'static str {
        match self {
            Self::List { .. } => "resources/list",
            Self::ListTemplates { .. } => "resources/templates/list",
            Self::Read { .. } => "resources/read",
        }
    }
}

/// Connection-owned resource operations. Concurrent requests settle independently.
#[async_trait]
pub trait McpResourceProvider: Send + Sync {
    async fn request(
        &self,
        request: McpResourceRequest,
        exec: ToolExecution,
    ) -> Result<Value, String>;
}

/// Registration disposer returned by the owning service facade.
pub type RegistrationDisposer = Arc<dyn Fn() + Send + Sync>;

/// Scoped MCP resource registry seam (`mcpResources`).
pub trait McpResourcesFacade: Send + Sync {
    fn register(
        &self,
        server: &str,
        provider: Arc<dyn McpResourceProvider>,
    ) -> Result<RegistrationDisposer, String>;
}

/// One dynamic literal system-prompt section.
pub struct SystemPromptSectionSpec {
    pub name: String,
    pub order: i64,
    pub interpolate: bool,
    pub text: Arc<dyn Fn(Option<ScopeKey>) -> String + Send + Sync>,
    pub replacement: Option<String>,
    pub retirement: Option<String>,
}

/// System-prompt registry seam. Implementations own scoped admission and the
/// exact retirement/replacement publication semantics of the core service.
pub trait SystemPromptFacade: Send + Sync {
    fn get_section_order(&self, key: &str) -> i64;
    fn section(&self, spec: SystemPromptSectionSpec) -> Result<RegistrationDisposer, String>;
}

/// Connection-owned values used by resource and prompt consumers.
#[derive(Clone)]
pub struct ServerContext {
    pub resources: Arc<dyn McpResourceProvider>,
    /// Literal prompt text, or empty when no server instructions are active.
    pub instructions: Arc<dyn Fn() -> String + Send + Sync>,
    /// On-demand server's catalog renderer. `None` means no catalog section.
    pub catalog: Option<Arc<dyn Fn(Option<ScopeKey>) -> String + Send + Sync>>,
}

/// Disposes every contribution made by [`register_server_context`].
pub struct ServerContextRegistration {
    disposers: Vec<RegistrationDisposer>,
}

impl ServerContextRegistration {
    /// Withdraw resources and prompt sections together. Repeated calls are harmless
    /// when the underlying service disposers are idempotent (their contract).
    pub fn dispose(self) {
        for disposer in self.disposers.into_iter().rev() {
            disposer();
        }
    }
}

/// Contribute server context to whichever optional composition services are mounted.
///
/// INTEGRATION POINT: native Cordis injection should call this only with the
/// services visible in the plugin's exact scope. The prompt facade must implement
/// scoped replacement/retirement; this function supplies the exact names, order,
/// literal interpolation setting, scope-aware text, and superseded notice.
pub fn register_server_context(
    server: &str,
    connection: ServerContext,
    resources: Option<Arc<dyn McpResourcesFacade>>,
    system_prompt: Option<Arc<dyn SystemPromptFacade>>,
) -> Result<ServerContextRegistration, String> {
    let mut disposers = Vec::new();
    if let Some(registry) = resources {
        disposers.push(registry.register(server, connection.resources.clone())?);
    }
    if let Some(prompt) = system_prompt {
        let superseded = format!(
            "The earlier instructions supplied by MCP server {} no longer apply.",
            serde_json::to_string(server).expect("server names serialize as JSON strings")
        );
        let instructions = connection.instructions.clone();
        disposers.push(prompt.section(SystemPromptSectionSpec {
            name: format!("mcp:{server}"),
            order: prompt.get_section_order("MCP_SERVERS"),
            interpolate: false,
            text: Arc::new(move |_scope| instructions()),
            replacement: Some(superseded.clone()),
            retirement: Some(superseded),
        })?);
        if let Some(catalog) = connection.catalog {
            disposers.push(prompt.section(SystemPromptSectionSpec {
                name: format!("mcp:{server}:tools"),
                order: prompt.get_section_order("MCP_SERVERS"),
                interpolate: false,
                text: catalog,
                replacement: None,
                retirement: None,
            })?);
        }
    }
    Ok(ServerContextRegistration { disposers })
}
