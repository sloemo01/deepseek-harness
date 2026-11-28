//! Model-facing `cordis_inspect` tool definition and pure presentation logic.

use crate::units::u091::inspect::ToolContextUnavailableError;
use async_trait::async_trait;
use serde_json::{Map, Value};

/// Pure replay-safe generic call presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericCallView {
    pub card: &'static str,
    pub kind: &'static str,
    pub title: String,
}

/// Render a provider directory or one exact query exactly as the oracle does.
pub fn present_inspect_call(args: Option<&Value>) -> GenericCallView {
    let query = args
        .and_then(Value::as_object)
        .and_then(|object| object.get("query"))
        .and_then(Value::as_object);
    let title = match query {
        None => "List Cordis Inspect Providers".to_owned(),
        Some(query) => format!(
            "Query Cordis {} {}.{}",
            query.get("platform").and_then(Value::as_str).unwrap_or(""),
            query.get("provider").and_then(Value::as_str).unwrap_or(""),
            query.get("method").and_then(Value::as_str).unwrap_or(""),
        ),
    };
    GenericCallView {
        card: "generic",
        kind: "read",
        title,
    }
}

/// Platform plane understood by the inspection router.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectPlatform {
    Host,
    Client,
}

impl InspectPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Client => "client",
        }
    }
}

/// Narrow facade of the Host inspect registry consumed by the per-session tool.
#[async_trait]
pub trait CordisInspectRouter: Send + Sync {
    /// Complete provider directory across Host and mirrored Client manifests.
    fn list(&self) -> Value;

    /// Execute one provider method. The integrating registry owns input/output
    /// schema validation, timeout, cancellation, and coded inspect errors.
    async fn query(
        &self,
        platform: InspectPlatform,
        provider: &str,
        method: &str,
        input: Option<Value>,
        agent: &str,
    ) -> Result<Value, String>;
}

/// Static tool metadata matching `defineTool` in the TypeScript package.
pub struct CordisInspectToolDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
    pub output_schema: Value,
    pub concurrency_safe: bool,
}

/// The exact model-facing tool schema and copy.
pub fn cordis_inspect_tool_definition() -> CordisInspectToolDefinition {
    let mut query_properties = Map::new();
    query_properties.insert(
        "platform".to_owned(),
        serde_json::json!({
            "type": "string",
            "required": true,
            "enum": ["host", "client"],
            "description": "Provider platform."
        }),
    );
    query_properties.insert(
        "provider".to_owned(),
        serde_json::json!({
            "type": "string",
            "required": true,
            "description": "Provider ID from the directory."
        }),
    );
    query_properties.insert(
        "method".to_owned(),
        serde_json::json!({
            "type": "string",
            "required": true,
            "description": "Method name from the directory."
        }),
    );
    query_properties.insert(
        "input".to_owned(),
        serde_json::json!({
            "type": "json",
            "description": "Arguments matching the method's input schema."
        }),
    );
    let mut parameters = Map::new();
    parameters.insert(
        "query".to_owned(),
        serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": query_properties,
        }),
    );
    CordisInspectToolDefinition {
        name: "cordis_inspect",
        description: "Inspect runtime APIs before writing or configuring plugins. Omit query to discover providers, methods, and input schemas; then query an exact entry from that directory. Read-only: cannot invoke business Service methods or modify the runtime. Client queries require a connected page.",
        parameters: Value::Object(parameters),
        output_schema: serde_json::json!({"type":"json"}),
        concurrency_safe: true,
    }
}

/// Errors raised before dispatch reaches the inspect registry.
#[derive(Debug, thiserror::Error)]
pub enum CordisInspectToolError {
    #[error(transparent)]
    ContextUnavailable(#[from] ToolContextUnavailableError),
    #[error("invalid arguments: {0}")]
    InvalidArguments(String),
    #[error("{0}")]
    QueryFailed(String),
}

fn required_string(
    object: &Map<String, Value>,
    key: &str,
) -> Result<String, CordisInspectToolError> {
    match object.get(key) {
        Some(Value::String(value)) if !value.is_empty() => Ok(value.clone()),
        _ => Err(CordisInspectToolError::InvalidArguments(format!(
            "{key} must be a non-empty string"
        ))),
    }
}

/// Execute the tool against its narrow registry facade. `arguments` is the
/// tool object's raw JSON arguments and `agent` is `None` exactly where the
/// TypeScript execution context has no Agent-backed session.
pub async fn execute_cordis_inspect(
    router: &dyn CordisInspectRouter,
    arguments: Option<&Value>,
    agent: Option<&str>,
) -> Result<Value, CordisInspectToolError> {
    let query = arguments
        .and_then(Value::as_object)
        .and_then(|object| object.get("query"));
    if query.is_none() || query.is_some_and(Value::is_null) {
        return Ok(serde_json::json!({ "providers": router.list() }));
    }
    let Some(query_object) = query.and_then(Value::as_object) else {
        return Err(CordisInspectToolError::InvalidArguments(
            "query must be an object".to_owned(),
        ));
    };
    let platform = required_string(query_object, "platform")?;
    let platform = match platform.as_str() {
        "host" => InspectPlatform::Host,
        "client" => InspectPlatform::Client,
        _ => {
            return Err(CordisInspectToolError::InvalidArguments(
                "platform must be one of: host, client".to_owned(),
            ));
        }
    };
    let provider = required_string(query_object, "provider")?;
    let method = required_string(query_object, "method")?;
    let agent = agent.ok_or_else(|| {
        ToolContextUnavailableError::new("Cordis inspection requires an Agent-backed session")
    })?;
    let input = query_object.get("input").cloned();
    let data = router
        .query(platform, &provider, &method, input, agent)
        .await
        .map_err(CordisInspectToolError::QueryFailed)?;
    let mut result = Map::new();
    result.insert(
        "platform".to_owned(),
        Value::String(platform.as_str().to_owned()),
    );
    result.insert("provider".to_owned(), Value::String(provider));
    result.insert("method".to_owned(), Value::String(method));
    result.insert("data".to_owned(), data);
    Ok(Value::Object(result))
}

/// Render output using the tool's exact text projection.
pub fn render_cordis_inspect_output(value: &Value) -> Vec<Value> {
    vec![serde_json::json!({
        "type": "text",
        "text": serde_json::to_string_pretty(value).expect("JSON values render as JSON"),
    })]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Router {
        listed: Value,
        calls: Mutex<Vec<(String, String, String)>>,
    }

    #[async_trait]
    impl CordisInspectRouter for Router {
        fn list(&self) -> Value {
            self.listed.clone()
        }

        async fn query(
            &self,
            platform: InspectPlatform,
            provider: &str,
            method: &str,
            _input: Option<Value>,
            _agent: &str,
        ) -> Result<Value, String> {
            self.calls.lock().unwrap().push((
                platform.as_str().to_owned(),
                provider.to_owned(),
                method.to_owned(),
            ));
            Ok(serde_json::json!({"answer":1}))
        }
    }

    #[test]
    fn presentation_titles_match_oracle() {
        assert_eq!(
            present_inspect_call(None).title,
            "List Cordis Inspect Providers"
        );
        let args = serde_json::json!({"query":{"platform":"client","provider":"Slots","method":"listSubTree"}});
        assert_eq!(
            present_inspect_call(Some(&args)).title,
            "Query Cordis client Slots.listSubTree"
        );
    }

    #[tokio::test]
    async fn omitted_query_lists_and_exact_query_dispatches() {
        let router = Router {
            listed: serde_json::json!([{"id":"Service"}]),
            calls: Mutex::new(vec![]),
        };
        let listed = execute_cordis_inspect(&router, None, Some("agent"))
            .await
            .unwrap();
        assert_eq!(listed["providers"][0]["id"], "Service");
        let args = serde_json::json!({"query":{"platform":"host","provider":"Service","method":"listService"}});
        let answer = execute_cordis_inspect(&router, Some(&args), Some("agent"))
            .await
            .unwrap();
        assert_eq!(answer["data"]["answer"], 1);
        assert_eq!(router.calls.lock().unwrap().len(), 1);
    }
}
