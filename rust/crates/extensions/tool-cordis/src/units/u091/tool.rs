//! Model-facing `cordis_inspect` tool definition and pure presentation logic.

use crate::units::u091::inspect::{ToolArgsError, ToolContextUnavailableError};
use async_trait::async_trait;
use serde_json::{Map, Value};

/// Cordis plugin name of the per-session tool entry.
pub const TOOL_CORDIS_PLUGIN_NAME: &str = "tool-cordis";

/// Required services of the per-session tool entry.
pub const TOOL_CORDIS_INJECT: [&str; 2] = ["tools", "cordisInspect"];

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
    /// Model-generated arguments violated the tool schema, exactly the
    /// `ToolArgsError` the TypeScript composition raises inside `defineTool`.
    #[error(transparent)]
    Args(#[from] ToolArgsError),
    #[error("{0}")]
    QueryFailed(String),
}

/// Validate raw tool arguments exactly as the composed TypeScript tool does:
/// `defineTool` runs `validateJsonSchemaValue` over the compiled parameter
/// schema before the body, so violations carry its path-qualified text in
/// schema-walk order — required properties first, then declared property
/// values in declaration order, then undeclared properties in input order.
/// The implicit parameter root is an open object; the `query` object is closed.
///
/// This mirror exists because the Rust tools lane does not exist yet; when it
/// lands, integration should prefer its validator and keep these exact
/// strings as the compatibility oracle.
pub fn validate_cordis_inspect_arguments(arguments: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    let Some(object) = arguments.as_object() else {
        violations.push("\"arguments\" must be an object".to_owned());
        return violations;
    };
    let Some(query) = object.get("query") else {
        return violations;
    };
    let Some(query_object) = query.as_object() else {
        violations.push("\"query\" must be an object".to_owned());
        return violations;
    };
    for key in ["platform", "provider", "method"] {
        if !query_object.contains_key(key) {
            violations.push(format!("missing required property \"query.{key}\""));
        }
    }
    if let Some(platform) = query_object.get("platform") {
        if !platform.is_string() {
            violations.push("\"query.platform\" must be a string".to_owned());
        } else if platform != "host" && platform != "client" {
            violations.push("\"query.platform\" must be one of [\"host\",\"client\"]".to_owned());
        }
    }
    for key in ["provider", "method"] {
        if let Some(value) = query_object.get(key) {
            if !value.is_string() {
                violations.push(format!("\"query.{key}\" must be a string"));
            }
        }
    }
    // `input` is an annotation-only `json` schema: every lossless JSON value
    // is accepted without further constraint.
    for key in query_object.keys() {
        if !matches!(key.as_str(), "platform" | "provider" | "method" | "input") {
            violations.push(format!(
                "\"query.{key}\" is not a declared property (additionalProperties: false)"
            ));
        }
    }
    violations
}

/// The composed tool's concurrency classifier: the TypeScript `defineTool`
/// wrapper reports malformed arguments as exclusive and the tool body marks
/// every valid call parallel-safe because provider methods are read-only and
/// each Client query settles by its own request id.
pub fn cordis_inspect_concurrency_safe(arguments: &Value) -> bool {
    validate_cordis_inspect_arguments(arguments).is_empty()
}

/// The composed tool's call presentation: the TypeScript `defineTool` wrapper
/// soft-validates replayed arguments and falls back to no specialized view on
/// any mismatch, exactly so replay of older schema shapes never throws.
pub fn present_inspect_call_checked(arguments: &Value) -> Option<GenericCallView> {
    if !validate_cordis_inspect_arguments(arguments).is_empty() {
        return None;
    }
    Some(present_inspect_call(Some(arguments)))
}

/// Execute the tool against its narrow registry facade. `arguments` is the
/// tool object's raw JSON arguments and `agent` is `None` exactly where the
/// TypeScript execution context has no Agent-backed session. Arguments are
/// validated first, mirroring the `defineTool` wrapper's `ToolArgsError`
/// rejection before the tool body runs.
pub async fn execute_cordis_inspect(
    router: &dyn CordisInspectRouter,
    arguments: Option<&Value>,
    agent: Option<&str>,
) -> Result<Value, CordisInspectToolError> {
    let empty = Value::Object(Map::new());
    let arguments = arguments.unwrap_or(&empty);
    let violations = validate_cordis_inspect_arguments(arguments);
    if !violations.is_empty() {
        return Err(ToolArgsError::new(violations).into());
    }
    let object = arguments
        .as_object()
        .expect("validated arguments are objects");
    let Some(query) = object.get("query") else {
        return Ok(serde_json::json!({ "providers": router.list() }));
    };
    let query_object = query.as_object().expect("validated query is an object");
    let platform_text = query_object
        .get("platform")
        .and_then(Value::as_str)
        .expect("validated platform is a string");
    let platform = match platform_text {
        "host" => InspectPlatform::Host,
        "client" => InspectPlatform::Client,
        other => unreachable!("validated platform enum rejects {other:?}"),
    };
    let provider = query_object
        .get("provider")
        .and_then(Value::as_str)
        .expect("validated provider is a string");
    let method = query_object
        .get("method")
        .and_then(Value::as_str)
        .expect("validated method is a string");
    let agent = agent.ok_or_else(|| {
        ToolContextUnavailableError::new("Cordis inspection requires an Agent-backed session")
    })?;
    let input = query_object.get("input").cloned();
    let data = router
        .query(platform, provider, method, input, agent)
        .await
        .map_err(CordisInspectToolError::QueryFailed)?;
    let mut result = Map::new();
    result.insert(
        "platform".to_owned(),
        Value::String(platform.as_str().to_owned()),
    );
    result.insert("provider".to_owned(), Value::String(provider.to_owned()));
    result.insert("method".to_owned(), Value::String(method.to_owned()));
    result.insert("data".to_owned(), data);
    Ok(Value::Object(result))
}

/// Render output using the tool's exact text projection: the oracle emits
/// `JSON.stringify(value, null, 2)`, including its ECMA-262 number formatting.
pub fn render_cordis_inspect_output(value: &Value) -> Vec<Value> {
    vec![serde_json::json!({
        "type": "text",
        "text": crate::units::u091::json::to_js_json_pretty(value),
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
        assert_eq!(answer["platform"], "host");
        assert_eq!(answer["provider"], "Service");
        assert_eq!(answer["method"], "listService");
        assert_eq!(router.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn malformed_queries_reject_before_dispatch() {
        // The oracle rejects every one of these through schema validation
        // before the registry is ever consulted.
        for query in [
            serde_json::json!(null),
            serde_json::json!({}),
            serde_json::json!({"platform":"host","provider":"Service"}),
            serde_json::json!({"platform":"other","provider":"Service","method":"listService"}),
        ] {
            let router = Router {
                listed: serde_json::json!([]),
                calls: Mutex::new(vec![]),
            };
            let args = serde_json::json!({"query": query});
            let error = execute_cordis_inspect(&router, Some(&args), Some("agent"))
                .await
                .unwrap_err();
            assert!(
                matches!(error, CordisInspectToolError::Args(_)),
                "query {query} must reject as invalid arguments"
            );
            assert!(router.calls.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn validation_violations_carry_exact_oracle_text() {
        assert_eq!(
            validate_cordis_inspect_arguments(&serde_json::json!({"query": null})),
            ["\"query\" must be an object"]
        );
        assert_eq!(
            validate_cordis_inspect_arguments(&serde_json::json!({"query": {}})),
            [
                "missing required property \"query.platform\"",
                "missing required property \"query.provider\"",
                "missing required property \"query.method\"",
            ]
        );
        assert_eq!(
            validate_cordis_inspect_arguments(
                &serde_json::json!({"query":{"platform":"other","provider":"Service","method":"listService"}})
            ),
            ["\"query.platform\" must be one of [\"host\",\"client\"]"]
        );
        assert_eq!(
            validate_cordis_inspect_arguments(
                &serde_json::json!({"query":{"platform":"host","provider":"Service","method":"m","extra":1}})
            ),
            ["\"query.extra\" is not a declared property (additionalProperties: false)"]
        );
        // Empty-string provider/method satisfy the schema: only the enum
        // constrains platform, so discovery shapes like this reach dispatch.
        assert!(
            validate_cordis_inspect_arguments(
                &serde_json::json!({"query":{"platform":"host","provider":"","method":""}})
            )
            .is_empty()
        );
        // The implicit parameter root is open; unrelated keys are accepted.
        assert!(validate_cordis_inspect_arguments(&serde_json::json!({"unrelated": 1})).is_empty());
    }

    #[test]
    fn concurrency_classification_matches_composed_oracle() {
        assert!(cordis_inspect_concurrency_safe(&serde_json::json!({})));
        assert!(cordis_inspect_concurrency_safe(
            &serde_json::json!({"query":{"platform":"client","provider":"Service","method":"listService"}})
        ));
        assert!(!cordis_inspect_concurrency_safe(
            &serde_json::json!({"query":{}})
        ));
    }

    #[test]
    fn checked_presentation_soft_validates() {
        assert!(
            present_inspect_call_checked(&serde_json::json!({"query":{}})).is_none(),
            "invalid replayed arguments fall back to the generic view"
        );
        let view = present_inspect_call_checked(
            &serde_json::json!({"query":{"platform":"host","provider":"Service","method":"listService"}}),
        )
        .expect("valid arguments present");
        assert_eq!(view.title, "Query Cordis host Service.listService");
    }

    #[tokio::test]
    async fn agentless_query_requires_agent_but_discovery_does_not() {
        let router = Router {
            listed: serde_json::json!([]),
            calls: Mutex::new(vec![]),
        };
        let args = serde_json::json!({"query":{"platform":"host","provider":"Service","method":"listService"}});
        let error = execute_cordis_inspect(&router, Some(&args), None)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Cordis inspection requires an Agent-backed session"
        );
        assert!(
            execute_cordis_inspect(&router, None, None).await.is_ok(),
            "discovery listing does not require an Agent"
        );
    }

    #[test]
    fn render_output_is_pretty_json_text() {
        let value = serde_json::json!({"providers": []});
        let rendered = render_cordis_inspect_output(&value);
        assert_eq!(
            rendered,
            vec![serde_json::json!({
                "type": "text",
                "text": "{\n  \"providers\": []\n}",
            })]
        );
    }

    #[test]
    fn plugin_metadata_matches_oracle_entries() {
        assert_eq!(TOOL_CORDIS_PLUGIN_NAME, "tool-cordis");
        assert_eq!(TOOL_CORDIS_INJECT, ["tools", "cordisInspect"]);
    }
}
