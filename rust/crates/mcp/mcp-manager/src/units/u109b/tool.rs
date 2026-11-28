use super::client::{McpError, ToolClient, ToolDefinition};
use async_trait::async_trait;
use dsh_fs_fs::units::u113a::tool_facade::{
    Tool, ToolContext, ToolError, ToolSchema, canonical_tool_schema,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub fn public_tool_name(server: &str, raw: &str) -> String {
    let joined = format!("mcp__{server}__{raw}");
    let normalized: String = joined
        .encode_utf16()
        .map(|unit| match unit {
            45 | 48..=57 | 65..=90 | 95 | 97..=122 => {
                char::from_u32(u32::from(unit)).expect("ASCII")
            }
            _ => '_',
        })
        .collect();
    if normalized == joined && normalized.len() <= 64 {
        return normalized;
    }
    let hash = format!(
        "{:x}",
        Sha256::digest(format!("{server}\0{raw}").as_bytes())
    );
    format!(
        "{}_{}",
        &normalized[..normalized.len().min(51)],
        &hash[..12]
    )
}

pub struct McpTool {
    name: String,
    definition: ToolDefinition,
    client: Arc<dyn ToolClient>,
    validator: Option<Result<jsonschema::Validator, String>>,
}

impl McpTool {
    pub(crate) fn new(
        name: String,
        definition: ToolDefinition,
        client: Arc<dyn ToolClient>,
    ) -> Self {
        let validator = definition.output_schema.as_ref().map(|schema| {
            jsonschema::draft7::options()
                .build(&Value::Object(schema.clone()))
                .map_err(|error| error.to_string())
        });
        Self {
            name,
            definition,
            client,
            validator,
        }
    }

    pub fn present_call(&self, input: &Value) -> Value {
        json!({"kind":"tool", "name":self.name, "input":input})
    }

    pub fn present_result(&self, value: &Value) -> Option<Value> {
        let content = value.get("content")?.as_array()?;
        Some(
            json!({"kind":"tool", "name":self.name, "text":result_text(content, &self.definition.name)}),
        )
    }

    fn invalid_result(&self, reason: impl std::fmt::Display) -> ToolError {
        ToolError::new(
            "McpToolError",
            "MCP_INVALID_RESULT",
            format!(
                "Tool \"{}\" returned an invalid MCP result: {reason}",
                self.definition.name
            ),
        )
    }
}

#[async_trait]
impl Tool for McpTool {
    fn schema(&self) -> ToolSchema {
        canonical_tool_schema(
            self.name.clone(),
            self.definition.description.clone(),
            Value::Object(self.definition.input_schema.clone()),
        )
    }

    fn output_schema(&self) -> Value {
        json!({
            "type":"object",
            "properties":{
                "content":{"type":"array","items":{},"description":"MCP content blocks in order. An image block is an Image when the program can read it; otherwise it is the raw MCP block."},
                "structuredContent": self.definition.output_schema.as_ref().map_or(json!({}), |schema| json!(schema))
            },
            "required": if self.definition.output_schema.is_some() { vec!["content","structuredContent"] } else { vec!["content"] },
            "additionalProperties":false
        })
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        if self.definition.requires_task {
            return Err(ToolError::new(
                "McpToolError",
                "MCP_UNSUPPORTED_TASK_EXECUTION",
                format!(
                    "Tool \"{}\" requires task-based execution, which this bridge does not support",
                    self.definition.name
                ),
            ));
        }
        if let Some(Err(error)) = &self.validator {
            return Err(self.invalid_result(format_args!(
                "its output schema cannot be compiled: {error}"
            )));
        }
        let arguments = match input {
            Value::Object(map) => map,
            _ => Default::default(),
        };
        let result = self
            .client
            .call_tool(&self.definition.name, arguments, &context.cancellation)
            .await
            .map_err(as_tool_error)?;
        let parsed = parse_result(result).map_err(|error| self.invalid_result(error))?;
        if parsed.is_error {
            return Err(ToolError::new(
                "McpToolError",
                "MCP_TOOL_ERROR",
                result_text(&parsed.content, &self.definition.name),
            ));
        }
        let mut value = json!({"content":parsed.content});
        if let Some(Ok(validator)) = &self.validator {
            let structured = parsed
                .structured
                .as_ref()
                .ok_or_else(|| self.invalid_result("structuredContent is missing"))?;
            validator
                .validate(structured)
                .map_err(|error| self.invalid_result(error))?;
        }
        if let Some(structured) = parsed.structured {
            value["structuredContent"] = structured;
        }
        Ok(value)
    }
}

pub(crate) fn as_tool_error(error: McpError) -> ToolError {
    let name = if error.code == "ABORTED" {
        "AbortError"
    } else {
        "McpToolError"
    };
    ToolError::new(name, error.code, error.message)
}

struct Parsed {
    content: Vec<Value>,
    structured: Option<Value>,
    is_error: bool,
}

fn parse_result(value: Value) -> Result<Parsed, &'static str> {
    let Value::Object(mut result) = value else {
        return Err("expected an object");
    };
    let is_error = match result.remove("isError") {
        Some(Value::Bool(value)) => value,
        None => false,
        _ => return Err("isError must be a boolean"),
    };
    let Some(Value::Array(content)) = result.remove("content") else {
        return Err("content must be an array");
    };
    for block in &content {
        let string = |key: &str| block.get(key).is_some_and(Value::is_string);
        let valid = match block.get("type").and_then(Value::as_str) {
            Some("text") => string("text"),
            Some("image" | "audio") => string("mimeType") && string("data"),
            Some("resource_link") => string("name") && string("uri"),
            Some("resource") => block.get("resource").is_some_and(|resource| {
                resource.get("uri").is_some_and(Value::is_string)
                    && (resource.get("text").is_some_and(Value::is_string)
                        || resource.get("blob").is_some_and(Value::is_string))
            }),
            _ => false,
        };
        if !valid {
            return Err("content contains an invalid MCP block");
        }
    }
    Ok(Parsed {
        content,
        structured: result.remove("structuredContent"),
        is_error,
    })
}

fn result_text(content: &[Value], raw_name: &str) -> String {
    if content.is_empty() {
        return format!("({raw_name} returned no model-visible content)");
    }
    content.iter().map(|block| {
        let field = |key: &str| block.get(key).and_then(Value::as_str);
        let media = || field("mimeType").unwrap_or("unknown media type");
        match field("type") {
            Some("text") => field("text").unwrap_or_default().to_owned(),
            Some("resource_link") => match (field("name"), field("uri")) {
                (Some(name), Some(uri)) => format!("Resource link: {name} ({uri})"),
                _ => "[resource link unavailable: the MCP block is missing its name or URI]".to_owned(),
            },
            Some("image") => format!("[image unavailable: {}; no attachment store is mounted; raw image data remains available to programmatic callers]", media()),
            Some("audio") => format!("[audio result unsupported: {}; raw audio data remains available to programmatic callers]", media()),
            Some("resource") => "[embedded resource unsupported; raw resource data remains available to programmatic callers]".to_owned(),
            Some(kind) => format!("[unsupported MCP content type: {kind}]"),
            None => "[unsupported MCP content block: expected an object]".to_owned(),
        }
    }).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_ts_utf16_and_hash_rules() {
        assert_eq!(public_tool_name("good", "a-B_9"), "mcp__good__a-B_9");
        assert!(public_tool_name("good", "🚀").starts_with("mcp__good_____"));
        assert_ne!(
            public_tool_name("good", "a.b"),
            public_tool_name("good", "a/b")
        );
        assert_eq!(public_tool_name("good", &"x".repeat(100)).len(), 64);
    }

    #[test]
    fn content_projects_in_order_and_rejects_malformed_results() {
        let result = parse_result(
            json!({"content":[{"type":"text","text":"first"},{"type":"resource_link",
            "name":"guide","uri":"resource://guide"}],"structuredContent":null}),
        )
        .unwrap();
        assert_eq!(result.structured, Some(Value::Null));
        assert_eq!(
            result_text(&result.content, "read"),
            "first\nResource link: guide (resource://guide)"
        );
        assert_eq!(
            result_text(&[], "read"),
            "(read returned no model-visible content)"
        );
        assert!(parse_result(json!({"content":[{"type":"text","text":7}]})).is_err());
        assert!(parse_result(json!({"content":[],"isError":"true"})).is_err());
    }
}
