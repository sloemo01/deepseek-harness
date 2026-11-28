use async_trait::async_trait;
pub use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use dsh_mcp_mcp_client::units::u106a::Client;
use serde_json::{Map, Value};
use tokio::sync::watch;

#[derive(Clone, Debug)]
pub struct McpError {
    pub code: &'static str,
    pub message: String,
}

impl McpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for McpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for McpError {}

impl From<dsh_mcp_mcp_client::units::u106a::McpError> for McpError {
    fn from(error: dsh_mcp_mcp_client::units::u106a::McpError) -> Self {
        Self::new(error.code, error.message)
    }
}

pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Map<String, Value>,
    pub output_schema: Option<Map<String, Value>>,
    pub requires_task: bool,
}

#[async_trait]
pub trait ToolClient: Send + Sync {
    fn tool_changes(&self) -> watch::Receiver<u64>;
    fn is_closed(&self) -> bool;
    async fn closed(&self);
    async fn close(&self) -> Result<(), McpError>;
    async fn list_tools(&self, token: &CancellationToken) -> Result<Vec<ToolDefinition>, McpError>;
    async fn call_tool(
        &self,
        name: &str,
        arguments: Map<String, Value>,
        token: &CancellationToken,
    ) -> Result<Value, McpError>;
}

#[async_trait]
impl ToolClient for Client {
    fn tool_changes(&self) -> watch::Receiver<u64> {
        self.tool_changes()
    }
    fn is_closed(&self) -> bool {
        self.is_closed()
    }
    async fn closed(&self) {
        self.closed().await;
    }
    async fn close(&self) -> Result<(), McpError> {
        Ok(self.close().await?)
    }
    async fn list_tools(&self, token: &CancellationToken) -> Result<Vec<ToolDefinition>, McpError> {
        Ok(self
            .list_tools(token)
            .await?
            .into_iter()
            .map(|tool| {
                let requires_task = tool.requires_task();
                ToolDefinition {
                    name: tool.name,
                    description: tool.description,
                    input_schema: tool.input_schema,
                    output_schema: tool.output_schema,
                    requires_task,
                }
            })
            .collect())
    }
    async fn call_tool(
        &self,
        name: &str,
        arguments: Map<String, Value>,
        token: &CancellationToken,
    ) -> Result<Value, McpError> {
        Ok(self.call_tool(name, arguments, token).await?)
    }
}
