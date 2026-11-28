use async_trait::async_trait;
use dsh_core::error::HarnessError;
pub use dsh_llm_llm::units::u085b::ToolSchema;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
pub use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct ToolContext {
    pub cwd: PathBuf,
    pub cancellation: CancellationToken,
}

impl ToolContext {
    pub fn check_cancelled(&self) -> Result<(), ToolError> {
        if self.cancellation.is_cancelled() {
            return Err(ToolError::new("AbortError", "ABORTED", "tool call aborted"));
        }
        Ok(())
    }

    pub async fn cancelled(&self) {
        self.cancellation.cancelled().await;
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ToolError {
    pub name: &'static str,
    pub code: &'static str,
    pub message: String,
}

impl ToolError {
    pub fn new(name: &'static str, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            name,
            code,
            message: message.into(),
        }
    }

    pub fn invalid_args(message: impl Into<String>) -> Self {
        Self::new("ToolArgsError", "INVALID_ARGS", message)
    }
}

impl From<crate::FsError> for ToolError {
    fn from(error: crate::FsError) -> Self {
        Self::new("FsError", error.code.as_str(), error.to_string())
    }
}

impl From<ToolError> for HarnessError {
    fn from(error: ToolError) -> Self {
        HarnessError::coded(error.code, error.message)
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ToolError {}

/// Build the canonical model-facing schema from a raw JSON Schema object.
///
/// The LLM wire contract stores parameters as a typed JSON object rather than
/// the legacy `input_schema`/`Value` pair. Tool authors pass their object here
/// so a malformed authored schema fails loudly at composition time.
pub fn canonical_tool_schema(
    name: impl Into<String>,
    description: impl Into<String>,
    parameters: Value,
) -> ToolSchema {
    ToolSchema {
        defer_loading: None,
        name: name.into(),
        description: description.into(),
        parameters: parameters
            .as_object()
            .expect("tool parameter schema must be a JSON object")
            .clone(),
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn schema(&self) -> ToolSchema;
    fn output_schema(&self) -> Value;

    /// Return the canonical JSON value after all work owned by the call settles.
    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_shared_and_coded() {
        let context = ToolContext {
            cwd: PathBuf::new(),
            cancellation: CancellationToken::new(),
        };
        assert!(context.check_cancelled().is_ok());
        context.clone().cancellation.cancel();
        let error = context.check_cancelled().unwrap_err();
        assert_eq!((error.name, error.code), ("AbortError", "ABORTED"));
    }
}
