mod render;

use dsh_fs_fs::units::u113a::tool_facade::{Tool, ToolContext, ToolError, ToolSchema};
use dsh_lsp_lsp::units::u111a::{Operation, Position, Query, QueryResult, Service};
use dsh_prelude::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::num::NonZeroUsize;
use std::sync::Arc;

pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
pub const PROMPT: &str = "Use search/read for ordinary navigation. Use lsp when textual matches are ambiguous or before a change requires precise definitions, implementations, or references. Positions are one-based line and character (UTF-16) at the cursor; an off-symbol position may return no results. findReferences always includes the declaration.";
const OPERATIONS: [&str; 4] = [
    "goToDefinition",
    "findReferences",
    "goToImplementation",
    "hover",
];

pub struct LspTool {
    service: Arc<Service>,
    max_locations: NonZeroUsize,
    max_result_chars: NonZeroUsize,
}

impl LspTool {
    pub const DEFAULT_MAX_LOCATIONS: NonZeroUsize = NonZeroUsize::new(100).unwrap();
    pub const DEFAULT_MAX_RESULT_CHARS: NonZeroUsize = NonZeroUsize::new(16_000).unwrap();

    pub fn new(
        service: Arc<Service>,
        max_locations: NonZeroUsize,
        max_result_chars: NonZeroUsize,
    ) -> Self {
        Self {
            service,
            max_locations,
            max_result_chars,
        }
    }

    pub fn render(&self, result: &QueryResult) -> String {
        render::format_result(
            result,
            self.max_locations.get(),
            self.max_result_chars.get(),
        )
    }

    pub fn present_call(input: &Value) -> Option<Value> {
        let input = Input::deserialize(input).ok()?;
        let line = zero_based(input.line, "line").ok()? + 1;
        let character = zero_based(input.character, "character").ok()? + 1;
        Some(json!({
            "card": "generic",
            "kind": "search",
            "title": format!("LSP {} {}:{line}:{character}", input.operation, input.file_path),
            "locations": [{"path": input.file_path, "line": line}]
        }))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    operation: String,
    file_path: String,
    line: f64,
    character: f64,
}

impl Input {
    fn query(self, context: &ToolContext) -> Result<Query, ToolError> {
        let operation = match self.operation.as_str() {
            "goToDefinition" => Operation::GoToDefinition,
            "findReferences" => Operation::FindReferences,
            "goToImplementation" => Operation::GoToImplementation,
            "hover" => Operation::Hover,
            _ => {
                return Err(ToolError::invalid_args(format!(
                    "operation must be one of {}",
                    OPERATIONS.join(", ")
                )));
            }
        };
        if self.file_path.trim().is_empty() {
            return Err(ToolError::invalid_args(
                "file_path must be a non-empty string",
            ));
        }
        let position = Position {
            line: zero_based(self.line, "line")?,
            character: zero_based(self.character, "character")?,
        };
        let workspace = context
            .cwd
            .to_str()
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                ToolError::new(
                    "LspError",
                    "LSP_WORKSPACE_REQUIRED",
                    "the lsp tool requires a session workspace cwd",
                )
            })?;
        Ok(Query {
            operation,
            file_path: self.file_path,
            position,
            workspace_root: workspace.into(),
        })
    }
}

fn zero_based(value: f64, name: &str) -> Result<u64, ToolError> {
    if !(1.0..u64::MAX as f64).contains(&value) || value.fract() != 0.0 {
        return Err(ToolError::invalid_args(format!(
            "{name} must be a positive integer (one-based)"
        )));
    }
    Ok(value as u64 - 1)
}

#[async_trait]
impl Tool for LspTool {
    fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: "lsp".into(),
            description: "Query a language server for precise code navigation. operation is one of goToDefinition, findReferences, goToImplementation, hover. line and character are one-based UTF-16 cursor coordinates. findReferences includes the declaration.".into(),
            input_schema: json!({
                "type": "object", "additionalProperties": false,
                "required": ["operation", "file_path", "line", "character"],
                "properties": {
                    "operation": {"type": "string", "enum": OPERATIONS,
                        "description": "goToDefinition, findReferences, goToImplementation, or hover."},
                    "file_path": {"type": "string", "description": "The source file to query, relative to the workspace or absolute."},
                    "line": {"type": "number", "description": "One-based line of the cursor."},
                    "character": {"type": "number", "description": "One-based UTF-16 column of the cursor."}
                }
            }),
        }
    }

    fn output_schema(&self) -> Value {
        let position = json!({"type":"object", "additionalProperties":false,
            "required":["line","character"],"properties":{"line":{"type":"integer"},"character":{"type":"integer"}}});
        let range = json!({"type":"object", "additionalProperties":false,
            "required":["start","end"],"properties":{"start":position,"end":position}});
        json!({"oneOf":[
            {"type":"object","additionalProperties":false,
                "required":["kind","locations","resolvedWorkspaceUri"], "properties":{
                    "kind":{"type":"string","const":"locations"},
                    "locations":{"type":"array","items":{"type":"object","additionalProperties":false,
                        "required":["uri","range"],"properties":{"uri":{"type":"string"},"range":range}}},
                    "resolvedWorkspaceUri":{"type":"string"}
                }},
            {"type":"object","additionalProperties":false,"required":["kind","hover"], "properties":{
                "kind":{"type":"string","const":"hover"},"hover":{"oneOf":[{"type":"null"},
                    {"type":"object","additionalProperties":false, "required":["contents"],
                        "properties":{"contents":{"type":"string"},"range":range}}]}
                }}
        ]})
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        let input: Input = serde_json::from_value(input)
            .map_err(|error| ToolError::invalid_args(error.to_string()))?;
        let result = self
            .service
            .query(input.query(context)?, &context.cancellation)
            .await
            .map_err(|error| ToolError::new("LspError", error.code, error.message))?;
        serde_json::to_value(result).map_err(|error| {
            ToolError::new("LspError", "LSP_MALFORMED_RESPONSE", error.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_lsp_lsp::units::u111a::{CancellationToken, LspError, Provider, ProviderId};
    use std::collections::BTreeMap;

    struct ProviderFixture {
        id: ProviderId,
        extensions: BTreeMap<String, String>,
    }

    #[async_trait]
    impl Provider for ProviderFixture {
        fn id(&self) -> &ProviderId {
            &self.id
        }
        fn extensions(&self) -> &BTreeMap<String, String> {
            &self.extensions
        }
        async fn query(
            &self,
            query: Query,
            language: &str,
            _: &CancellationToken,
        ) -> Result<QueryResult, LspError> {
            assert_eq!(query.operation, Operation::Hover);
            assert_eq!(
                query.position,
                Position {
                    line: 2,
                    character: 3
                }
            );
            assert_eq!(query.workspace_root, "/repo");
            assert_eq!(language, "rust");
            Ok(QueryResult::Hover { hover: None })
        }
    }

    #[tokio::test]
    async fn converts_coordinates_and_preserves_the_unavailable_error() {
        let service = Arc::new(Service::default());
        let tool = LspTool::new(
            service.clone(),
            LspTool::DEFAULT_MAX_LOCATIONS,
            LspTool::DEFAULT_MAX_RESULT_CHARS,
        );
        let context = ToolContext {
            cwd: "/repo".into(),
            cancellation: CancellationToken::new(),
        };
        let args = json!({"operation":"hover","file_path":"main.rs","line":3.0,"character":4});
        assert_eq!(
            LspTool::present_call(&args).unwrap()["title"],
            "LSP hover main.rs:3:4"
        );
        assert_eq!(
            tool.execute(args.clone(), &context).await.unwrap_err().code,
            "LSP_UNAVAILABLE"
        );
        let _registration = service
            .register(Arc::new(ProviderFixture {
                id: ProviderId("fixture".into()),
                extensions: BTreeMap::from([(".rs".into(), "rust".into())]),
            }))
            .unwrap();
        let result = tool.execute(args.clone(), &context).await.unwrap();
        assert_eq!(result, json!({"kind":"hover","hover":null}));
        assert_eq!(
            tool.render(&serde_json::from_value(result).unwrap()),
            "No hover information."
        );
        let mut invalid = args;
        invalid["character"] = json!(0);
        assert_eq!(
            tool.execute(invalid, &context).await.unwrap_err().code,
            "INVALID_ARGS"
        );
    }
}
