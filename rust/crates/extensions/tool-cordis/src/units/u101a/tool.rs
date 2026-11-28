//! Model-facing `cordis_inspect` tool definition, validation, execution, and output projection.

use super::errors::{InspectQueryFailure, ToolArgsError, ToolContextUnavailableError};
use super::facades::{AbortSignal, AgentHandle, CordisInspectFacade, InspectPlatform};
use super::present::{GenericCallView, InspectCallArgs, InspectCallTarget, present_inspect_call};
use serde_json::{Map, Value};
use std::sync::Arc;

pub const TOOL_NAME: &str = "cordis_inspect";
pub const TOOL_DESCRIPTION: &str = "Inspect runtime APIs before writing or configuring plugins. Omit query to discover providers, methods, and input schemas; then query an exact entry from that directory. Read-only: cannot invoke business Service methods or modify the runtime. Client queries require a connected page.";

/// Model-facing schema fields of the registered tool.
#[derive(Debug, Clone, PartialEq)]
pub struct CordisInspectToolSchema {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// Execution context forwarded by the core tool executor.
#[derive(Clone)]
pub struct ToolExecutionContext {
    /// Agent-backed session caller. Discovery does not require it; exact queries do.
    pub agent: Option<AgentHandle>,
    /// Caller-owned cancellation signal.
    pub signal: AbortSignal,
}

/// Registry-ready `cordis_inspect` behavior. The concrete core tool registry
/// lane adapts this type into its own `ToolDefinition` without changing semantics.
#[derive(Clone)]
pub struct CordisInspectTool {
    inspect: Arc<dyn super::facades::CordisInspectFacade>,
}

impl CordisInspectTool {
    pub fn new(inspect: Arc<dyn CordisInspectFacade>) -> Self {
        Self { inspect }
    }

    /// Exact model-facing schema after `defineTool` compiles the author DSL.
    pub fn schema(&self) -> CordisInspectToolSchema {
        CordisInspectToolSchema {
            name: TOOL_NAME,
            description: TOOL_DESCRIPTION,
            parameters: cordis_inspect_parameters(),
        }
    }

    /// `defineTool` first validates arbitrary input; only valid arguments reach
    /// the author classifier, which is unconditionally true for this read-only tool.
    pub fn is_concurrency_safe(&self, args: &Value) -> bool {
        validate_cordis_inspect_args(args).is_empty()
    }

    /// Replay-safe pending presentation. Malformed historical arguments fall
    /// back to the generic registry presentation, exactly as `defineTool` does.
    pub fn present_call(&self, args: &Value) -> Option<GenericCallView> {
        if !validate_cordis_inspect_args(args).is_empty() {
            return None;
        }
        Some(present_inspect_call(&inspect_call_args(args)))
    }

    /// Execute after strict `defineTool` validation.
    pub async fn execute(
        &self,
        args: &Value,
        exec: ToolExecutionContext,
    ) -> Result<Value, CordisInspectToolError> {
        let violations = validate_cordis_inspect_args(args);
        if !violations.is_empty() {
            return Err(ToolArgsError::new(violations).into());
        }
        let object = args.as_object().expect("validated object root");
        let Some(query) = object.get("query") else {
            let providers = serde_json::to_value(self.inspect.list())
                .expect("inspect provider manifests serialize as JSON");
            return Ok(object_value([("providers", providers)]));
        };
        let query_object = query.as_object().expect("validated query object");
        let platform_text = query_object
            .get("platform")
            .and_then(Value::as_str)
            .expect("validated platform");
        let platform = match platform_text {
            "host" => InspectPlatform::Host,
            "client" => InspectPlatform::Client,
            _ => unreachable!("validated platform enum"),
        };
        let provider = query_object
            .get("provider")
            .and_then(Value::as_str)
            .expect("validated provider")
            .to_owned();
        let method = query_object
            .get("method")
            .and_then(Value::as_str)
            .expect("validated method")
            .to_owned();
        let input = query_object.get("input").cloned();
        let agent = require_agent(exec.agent)?;
        let data = self
            .inspect
            .query(platform, &provider, &method, input, agent, exec.signal)
            .await
            .map_err(CordisInspectToolError::Query)?;
        let mut result = Map::new();
        result.insert(
            "platform".to_owned(),
            Value::String(platform_text.to_owned()),
        );
        result.insert("provider".to_owned(), Value::String(provider));
        result.insert("method".to_owned(), Value::String(method));
        result.insert("data".to_owned(), data);
        Ok(Value::Object(result))
    }

    /// Exact output render callback: one text block containing
    /// `JSON.stringify(value, null, 2)`. Arguments are intentionally unused.
    pub fn render_output(&self, _args: &Value, value: &Value) -> Vec<Value> {
        render_cordis_inspect_output(value)
    }

    /// The author `{ type: 'json' }` output spec compiles to an annotation-only
    /// unconstrained JSON Schema object.
    pub fn output_schema(&self) -> Value {
        Value::Object(Map::new())
    }
}

/// Throw the exact context-unavailable failure when an exact query lacks an Agent.
fn require_agent(agent: Option<AgentHandle>) -> Result<AgentHandle, ToolContextUnavailableError> {
    agent.ok_or_else(|| {
        ToolContextUnavailableError::new("Cordis inspection requires an Agent-backed session")
    })
}

/// Errors raised by strict validation or the inspect registry.
#[derive(Debug, thiserror::Error)]
pub enum CordisInspectToolError {
    #[error(transparent)]
    Args(#[from] ToolArgsError),
    #[error(transparent)]
    ContextUnavailable(#[from] ToolContextUnavailableError),
    #[error(transparent)]
    Query(#[from] InspectQueryFailure),
}

impl CordisInspectToolError {
    pub fn harness_code(&self) -> Option<&str> {
        match self {
            Self::Args(_) => Some(ToolArgsError::CODE),
            Self::ContextUnavailable(_) => Some(ToolContextUnavailableError::CODE),
            Self::Query(error) => error.code.as_deref(),
        }
    }
}

fn object_value(fields: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in fields {
        map.insert(key.into(), value);
    }
    Value::Object(map)
}

/// Exact compiled parameter schema. The implicit root object remains open;
/// `required: true` author annotations move into each object schema's `required`.
pub fn cordis_inspect_parameters() -> Value {
    let platform = object_value([
        ("type", Value::String("string".to_owned())),
        (
            "description",
            Value::String("Provider platform.".to_owned()),
        ),
        (
            "enum",
            Value::Array(vec![
                Value::String("host".to_owned()),
                Value::String("client".to_owned()),
            ]),
        ),
    ]);
    let provider = object_value([
        ("type", Value::String("string".to_owned())),
        (
            "description",
            Value::String("Provider ID from the directory.".to_owned()),
        ),
    ]);
    let method = object_value([
        ("type", Value::String("string".to_owned())),
        (
            "description",
            Value::String("Method name from the directory.".to_owned()),
        ),
    ]);
    let input = object_value([(
        "description",
        Value::String("Arguments matching the method's input schema.".to_owned()),
    )]);
    let query_properties = object_value([
        ("platform", platform),
        ("provider", provider),
        ("method", method),
        ("input", input),
    ]);
    let query = object_value([
        ("type", Value::String("object".to_owned())),
        ("additionalProperties", Value::Bool(false)),
        ("properties", query_properties),
        (
            "required",
            Value::Array(vec![
                Value::String("platform".to_owned()),
                Value::String("provider".to_owned()),
                Value::String("method".to_owned()),
            ]),
        ),
    ]);
    object_value([
        ("type", Value::String("object".to_owned())),
        ("properties", object_value([("query", query)])),
    ])
}

fn missing_required(path: &str, key: &str) -> String {
    let property = if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    };
    format!("missing required property \"{property}\"")
}

fn canonical_array_index(key: &str) -> Option<u64> {
    if key.is_empty() || key.len() > 10 || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    if !key.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let index = key.parse::<u64>().ok()?;
    (index < u32::MAX as u64).then_some(index)
}

/// JavaScript `Object.keys` order: canonical array-index keys ascending, then
/// every other string key in insertion order.
fn js_object_key_order<'a>(object: &'a Map<String, Value>) -> Vec<&'a str> {
    let mut indexed = Vec::new();
    let mut ordinary = Vec::new();
    for key in object.keys() {
        if let Some(index) = canonical_array_index(key) {
            indexed.push((index, key.as_str()));
        } else {
            ordinary.push(key.as_str());
        }
    }
    indexed.sort_by_key(|(index, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key)| key)
        .chain(ordinary)
        .collect()
}

fn validate_string(object: &Map<String, Value>, key: &str, violations: &mut Vec<String>) {
    let Some(value) = object.get(key) else {
        return;
    };
    if !value.is_string() {
        violations.push(format!("\"query.{key}\" must be a string"));
    }
}

/// Validate arbitrary arguments against the compiled schema, producing the
/// same path-qualified messages and walk order as the Harness JSON-schema subset.
pub fn validate_cordis_inspect_args(args: &Value) -> Vec<String> {
    let Value::Object(root) = args else {
        return vec!["\"arguments\" must be an object".to_owned()];
    };
    let mut violations = Vec::new();
    let Some(query) = root.get("query") else {
        return violations;
    };
    let Value::Object(query_object) = query else {
        return vec!["\"query\" must be an object".to_owned()];
    };

    for key in ["platform", "provider", "method"] {
        if !query_object.contains_key(key) {
            violations.push(missing_required("query", key));
        }
    }

    if let Some(platform) = query_object.get("platform") {
        if !platform.is_string() {
            violations.push("\"query.platform\" must be a string".to_owned());
        } else if !matches!(platform.as_str(), Some("host" | "client")) {
            violations.push("\"query.platform\" must be one of [\"host\",\"client\"]".to_owned());
        }
    }
    validate_string(query_object, "provider", &mut violations);
    validate_string(query_object, "method", &mut violations);
    // `input` is the compiled annotation-only `json` schema: every JSON value is valid.

    for key in js_object_key_order(query_object) {
        if !matches!(key, "platform" | "provider" | "method" | "input") {
            violations.push(format!(
                "\"query.{key}\" is not a declared property (additionalProperties: false)"
            ));
        }
    }
    violations
}

fn inspect_call_args(args: &Value) -> InspectCallArgs {
    let query = args
        .as_object()
        .and_then(|object| object.get("query"))
        .and_then(Value::as_object)
        .map(|query| InspectCallTarget {
            platform: query
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            provider: query
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            method: query
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        });
    InspectCallArgs { query }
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
    use crate::units::u101a::facades::{
        CordisInspectProviderView, InspectPlatform, RegistrationDisposer,
    };
    use crate::units::u101a::providers::HostCordisInspectProviderRegistration;
    use async_trait::async_trait;
    use std::sync::Mutex;

    struct Registry {
        listed: Vec<CordisInspectProviderView>,
        calls: Mutex<Vec<(String, String, String, Option<Value>)>>,
    }

    #[async_trait]
    impl super::super::facades::CordisInspectFacade for Registry {
        fn register(
            &self,
            _registration: HostCordisInspectProviderRegistration,
        ) -> Result<Box<dyn RegistrationDisposer>, String> {
            unreachable!()
        }

        fn list(&self) -> Vec<CordisInspectProviderView> {
            self.listed.clone()
        }

        async fn query(
            &self,
            platform: InspectPlatform,
            provider: &str,
            method: &str,
            input: Option<Value>,
            _agent: AgentHandle,
            _signal: AbortSignal,
        ) -> Result<Value, InspectQueryFailure> {
            self.calls.lock().unwrap().push((
                platform.as_str().to_owned(),
                provider.to_owned(),
                method.to_owned(),
                input,
            ));
            Ok(serde_json::json!({"answer":42}))
        }
    }

    fn registry() -> Registry {
        Registry {
            listed: vec![],
            calls: Mutex::new(vec![]),
        }
    }

    fn exec(agent: Option<AgentHandle>) -> ToolExecutionContext {
        ToolExecutionContext {
            agent,
            signal: AbortSignal::new(),
        }
    }

    #[test]
    fn validation_matches_schema_edge_cases() {
        assert!(validate_cordis_inspect_args(&serde_json::json!({})).is_empty());
        assert_eq!(
            validate_cordis_inspect_args(&serde_json::json!({"query":null})),
            ["\"query\" must be an object"]
        );
        assert_eq!(
            validate_cordis_inspect_args(&serde_json::json!({"query":{}})),
            [
                "missing required property \"query.platform\"",
                "missing required property \"query.provider\"",
                "missing required property \"query.method\""
            ]
        );
        assert_eq!(
            validate_cordis_inspect_args(
                &serde_json::json!({"query":{"platform":"other","provider":"","method":""}})
            ),
            ["\"query.platform\" must be one of [\"host\",\"client\"]"]
        );
    }

    #[test]
    fn concurrency_classifier_validates_before_author_true() {
        let tool = CordisInspectTool::new(Arc::new(registry()));
        assert!(tool.is_concurrency_safe(&serde_json::json!({})));
        assert!(tool.is_concurrency_safe(
            &serde_json::json!({"query":{"platform":"host","provider":"Service","method":"listService"}})
        ));
        assert!(!tool.is_concurrency_safe(&serde_json::json!({"query":{}})));
    }

    #[tokio::test]
    async fn omitted_query_lists_and_render_matches_json_stringify() {
        let tool = CordisInspectTool::new(Arc::new(registry()));
        let value = tool
            .execute(&serde_json::json!({}), exec(None))
            .await
            .unwrap();
        assert_eq!(value, serde_json::json!({"providers":[]}));
        assert_eq!(
            tool.render_output(&serde_json::json!({}), &value),
            serde_json::json!([{"type":"text","text":"{\n  \"providers\": []\n}"}])
                .as_array()
                .unwrap()
                .clone()
        );
        assert_eq!(
            tool.present_call(&serde_json::json!({})).unwrap().title,
            "List Cordis Inspect Providers"
        );
    }

    #[tokio::test]
    async fn exact_query_forwards_input_agent_and_signal() {
        let registry = Arc::new(registry());
        let tool = CordisInspectTool::new(registry.clone());
        let input = serde_json::json!({"service":"tools"});
        let args = serde_json::json!({"query":{"platform":"host","provider":"Service","method":"listService","input":input}});
        let value = tool.execute(&args, exec(Some(Arc::new(())))).await.unwrap();
        assert_eq!(value["data"]["answer"], 42);
        assert_eq!(value["platform"], "host");
        let calls = registry.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].3, Some(input));
    }

    #[tokio::test]
    async fn exact_query_requires_agent_but_malformed_query_fails_first() {
        let tool = CordisInspectTool::new(Arc::new(registry()));
        let error = tool
            .execute(
                &serde_json::json!({"query":{"platform":"host","provider":"Service","method":"listService"}}),
                exec(None),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            CordisInspectToolError::ContextUnavailable(_)
        ));
        assert_eq!(
            error.to_string(),
            "Cordis inspection requires an Agent-backed session"
        );
        let malformed = tool
            .execute(&serde_json::json!({"query":null}), exec(None))
            .await
            .unwrap_err();
        assert_eq!(malformed.harness_code(), Some(ToolArgsError::CODE));
    }
}
