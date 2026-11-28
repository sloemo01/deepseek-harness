//! Canonical tool-definition fixtures for repository tests.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value as JsonValue;

pub const CONTENT_VALUE_SCHEMA: &str = r#"{"type":"array","items":{"type":"json"}}"#;

/// One model/content block used by fixture output.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentBlock {
    Text { text: String },
    Json(JsonValue),
}

impl ContentBlock {
    pub fn as_json(&self) -> JsonValue {
        match self {
            Self::Text { text } => dsh_prelude::serde_json::json!({"type":"text","text":text}),
            Self::Json(value) => value.clone(),
        }
    }
}

/// Registry-ready fixture definition. Product tools declare domain DTOs; this
/// fixture deliberately uses rendered content blocks as canonical JSON test value.
pub struct ContentToolFixture {
    pub name: String,
    pub description: String,
    pub parameters: JsonValue,
    pub execute: Box<dyn Fn(JsonValue) -> Result<Vec<ContentBlock>, String> + Send + Sync>,
}

impl std::fmt::Debug for ContentToolFixture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentToolFixture")
            .field("name", &self.name)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

pub fn define_content_tool_fixture(
    name: impl Into<String>,
    description: impl Into<String>,
    parameters: JsonValue,
    execute: impl Fn(JsonValue) -> Result<Vec<ContentBlock>, String> + Send + Sync + 'static,
) -> ContentToolFixture {
    ContentToolFixture {
        name: name.into(),
        description: description.into(),
        parameters,
        execute: Box::new(execute),
    }
}

/// Invocation input preserving parsed nested identity exactly.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolExecutionInput {
    pub call_id: String,
    pub name: String,
    pub arguments: JsonValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolExecutionResult {
    Success { content: Vec<JsonValue> },
    Failure { message: String },
}

/// Execute a registered fixture directly through the same prepare/dispatch/complete
/// conceptual boundary: unknown tools fail before invocation; encode failures are results.
pub fn execute_tool_fixture(
    fixtures: &HashMap<String, ContentToolFixture>,
    input: ToolExecutionInput,
) -> ToolExecutionResult {
    let Some(fixture) = fixtures.get(&input.name) else {
        return ToolExecutionResult::Failure {
            message: format!("unknown tool {}", input.name),
        };
    };
    match (fixture.execute)(input.arguments) {
        Ok(blocks) => ToolExecutionResult::Success {
            content: blocks.iter().map(ContentBlock::as_json).collect(),
        },
        Err(message) => ToolExecutionResult::Failure { message },
    }
}

/// Validate that raw model arguments encode as strict JSON before a fixture batch runs.
pub fn execute_model_tool_fixture(
    fixtures: &HashMap<String, ContentToolFixture>,
    input: ToolExecutionInput,
) -> ToolExecutionResult {
    if input.arguments.is_null() {
        return ToolExecutionResult::Failure {
            message: "model tool fixture arguments must encode as JSON".into(),
        };
    }
    execute_tool_fixture(fixtures, input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn fixture_returns_content_as_json() {
        let tool = define_content_tool_fixture("echo", "echo", json!({}), |args| {
            Ok(vec![ContentBlock::Text {
                text: args["text"].as_str().unwrap().into(),
            }])
        });
        let tools = HashMap::from([("echo".to_string(), tool)]);
        let result = execute_model_tool_fixture(
            &tools,
            ToolExecutionInput {
                call_id: "1".into(),
                name: "echo".into(),
                arguments: json!({"text":"hi"}),
            },
        );
        assert_eq!(
            result,
            ToolExecutionResult::Success {
                content: vec![json!({"type":"text","text":"hi"})]
            }
        );
    }
}
