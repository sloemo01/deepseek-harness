//! Content-valued fixture tool definition and the `defineTool` behavior it uses.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_llm_llm::units::u085a::{ContentBlock, ToolSchema};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value, json};

use super::schema::{
    parameter_schema_spec_to_json_schema, validate_json_schema_value,
    value_schema_spec_to_json_schema,
};
use super::types::{ToolExecutionResult, ToolFixtureError, ToolResult, ToolRunContext};

/// Boxed future returned by an asynchronous fixture body.
pub type FixtureFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
/// Fixture body producing the content blocks that deliberately become its canonical value.
pub type ContentFixtureExecute = dyn Fn(Value, ToolRunContext) -> FixtureFuture<Result<Vec<ContentBlock>, ToolFixtureError>>
    + Send
    + Sync;
/// Execution-prepared content projection.
pub type ContentProjection = dyn Fn(&ToolRunContext, &ToolExecutionResult) -> Result<Option<Vec<ContentBlock>>, ToolFixtureError>
    + Send
    + Sync;
/// Last-mile content transform.
pub type ContentFinalizer = dyn Fn(&ToolRunContext, &ToolExecutionResult) -> Result<Option<Vec<ContentBlock>>, ToolFixtureError>
    + Send
    + Sync;
/// Pure concurrency classifier.
pub type ConcurrencyClassifier = dyn Fn(&Value) -> bool + Send + Sync;
/// Opaque JSON render intent for a pending call. The presentation vocabulary owner is `dsh-tools`.
pub type PresentCall = dyn Fn(&Value) -> Option<Value> + Send + Sync;
/// Opaque JSON render intent for a completed call. The presentation vocabulary owner is `dsh-tools`.
pub type PresentResult = dyn Fn(&Value, &ToolResult) -> Option<Value> + Send + Sync;

/// Canonical tool-definition seam consumed by the fixture pipeline.
///
/// This is deliberately close to `packages/core/tools/src/contracts.ts`; the
/// canonical product owner remains the core tools migration unit. Keeping the
/// seam narrow here lets this test-support crate execute with real canonical
/// values even while that integration is still being assembled.
#[async_trait]
pub trait FixtureToolDefinition: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    /// Compiled raw JSON Schema for the implicit open parameter object.
    fn parameters(&self) -> &Value;
    /// Compiled raw JSON Schema enforced against every successful canonical value.
    fn output_schema(&self) -> &Value;
    fn defer_loading(&self) -> bool {
        false
    }
    fn timeout_ms(&self) -> Option<f64> {
        None
    }

    /// Run one accepted call and return its canonical lossless-JSON value.
    async fn execute(&self, args: Value, exec: ToolRunContext) -> Result<Value, ToolFixtureError>;

    /// Pure projection from validated arguments and canonical value to model content.
    fn render(&self, args: &Value, value: &Value) -> Result<Vec<ContentBlock>, ToolFixtureError>;

    /// Pure replayable presentation metadata projection.
    fn presentation_meta(
        &self,
        _args: &Value,
        _value: &Value,
    ) -> Result<Option<Value>, ToolFixtureError> {
        Ok(None)
    }

    /// Execution-prepared content installed before post-execute policy.
    fn project_content(
        &self,
        _exec: &ToolRunContext,
        _result: &ToolExecutionResult,
    ) -> Result<Option<Vec<ContentBlock>>, ToolFixtureError> {
        Ok(None)
    }

    /// Last-mile content transform applied to every normalized outcome.
    fn finalize_content(
        &self,
        _exec: &ToolRunContext,
        _result: &ToolExecutionResult,
    ) -> Result<Option<Vec<ContentBlock>>, ToolFixtureError> {
        Ok(None)
    }

    /// Fail-closed sibling-overlap classifier.
    fn is_concurrency_safe(&self, _args: &Value) -> bool {
        false
    }

    /// Pending-state presentation intent, represented losslessly as JSON.
    fn present_call(&self, _args: &Value) -> Option<Value> {
        None
    }

    /// Completed-state presentation intent, represented losslessly as JSON.
    fn present_result(&self, _args: &Value, _result: &ToolResult) -> Option<Value> {
        None
    }

    /// Project the model-facing schema fields.
    fn tool_schema(&self) -> ToolSchema {
        let parameters = self
            .parameters()
            .as_object()
            .cloned()
            .unwrap_or_else(Map::new);
        ToolSchema {
            defer_loading: self.defer_loading().then_some(true),
            name: self.name().to_owned(),
            description: self.description().to_owned(),
            parameters,
        }
    }
}

fn content_value_author_schema() -> Value {
    json!({ "type": "array", "items": { "type": "json" } })
}

/// Options for a fixture whose canonical value is its rendered content array.
///
/// This is the value-level Rust representation of
/// `ContentToolFixtureOptions<S>`: all runtime fields accepted by
/// `DefineToolOptions` remain present, while type inference is necessarily
/// replaced by dynamic JSON values.
pub struct ContentToolFixtureOptions {
    pub name: String,
    pub description: String,
    /// Author-facing implicit parameter schema (`ParameterSchemaSpec`) as JSON.
    pub parameters: Value,
    pub execute: Arc<ContentFixtureExecute>,
    pub defer_loading: bool,
    pub timeout_ms: Option<f64>,
    pub is_concurrency_safe: Option<Arc<ConcurrencyClassifier>>,
    pub project_content: Option<Arc<ContentProjection>>,
    pub finalize_content: Option<Arc<ContentFinalizer>>,
    pub present_call: Option<Arc<PresentCall>>,
    pub present_result: Option<Arc<PresentResult>>,
}

impl ContentToolFixtureOptions {
    /// Construct required fixture fields; optional pass-throughs remain public.
    pub fn new<F, Fut>(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: Value,
        execute: F,
    ) -> Self
    where
        F: Fn(Value, ToolRunContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<ContentBlock>, ToolFixtureError>> + Send + 'static,
    {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
            execute: Arc::new(move |args, exec| Box::pin(execute(args, exec))),
            defer_loading: false,
            timeout_ms: None,
            is_concurrency_safe: None,
            project_content: None,
            finalize_content: None,
            present_call: None,
            present_result: None,
        }
    }
}

/// Registry-ready fixture produced by [`define_content_tool_fixture`].
pub struct ContentToolFixture {
    name: String,
    description: String,
    parameters: Value,
    output_schema: Value,
    execute: Arc<ContentFixtureExecute>,
    defer_loading: bool,
    timeout_ms: Option<f64>,
    is_concurrency_safe: Option<Arc<ConcurrencyClassifier>>,
    project_content: Option<Arc<ContentProjection>>,
    finalize_content: Option<Arc<ContentFinalizer>>,
    present_call: Option<Arc<PresentCall>>,
    present_result: Option<Arc<PresentResult>>,
}

impl std::fmt::Debug for ContentToolFixture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentToolFixture")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("parameters", &self.parameters)
            .field("output_schema", &self.output_schema)
            .field("defer_loading", &self.defer_loading)
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}

fn schema_error(error: super::schema::SchemaError) -> ToolFixtureError {
    ToolFixtureError::unsupported_schema(error.message())
}

fn content_blocks_from_lossless_array(value: &Value) -> Vec<ContentBlock> {
    value
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .cloned()
                .map(|entry| {
                    dsh_prelude::serde_json::from_value::<ContentBlock>(entry.clone())
                        .unwrap_or(ContentBlock::Other(entry))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[async_trait]
impl FixtureToolDefinition for ContentToolFixture {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> &Value {
        &self.parameters
    }

    fn output_schema(&self) -> &Value {
        &self.output_schema
    }

    fn defer_loading(&self) -> bool {
        self.defer_loading
    }

    fn timeout_ms(&self) -> Option<f64> {
        self.timeout_ms
    }

    async fn execute(&self, args: Value, exec: ToolRunContext) -> Result<Value, ToolFixtureError> {
        let violations = validate_json_schema_value(&self.parameters, &args, "");
        if !violations.is_empty() {
            return Err(ToolFixtureError::invalid_args(&violations));
        }
        let blocks = (self.execute)(args, exec).await?;
        dsh_prelude::serde_json::to_value(blocks).map_err(|error| {
            ToolFixtureError::invalid_output(
                &self.name,
                &[format!("value snapshot failed: {error}")],
            )
        })
    }

    fn render(&self, _args: &Value, value: &Value) -> Result<Vec<ContentBlock>, ToolFixtureError> {
        // The fixture's render callback is the identity function. Unknown or
        // obsolete block shapes remain lossless through `ContentBlock::Other`.
        Ok(content_blocks_from_lossless_array(value))
    }

    fn project_content(
        &self,
        exec: &ToolRunContext,
        result: &ToolExecutionResult,
    ) -> Result<Option<Vec<ContentBlock>>, ToolFixtureError> {
        match &self.project_content {
            Some(project) => project(exec, result),
            None => Ok(None),
        }
    }

    fn finalize_content(
        &self,
        exec: &ToolRunContext,
        result: &ToolExecutionResult,
    ) -> Result<Option<Vec<ContentBlock>>, ToolFixtureError> {
        match &self.finalize_content {
            Some(finalize) => finalize(exec, result),
            None => Ok(None),
        }
    }

    fn is_concurrency_safe(&self, args: &Value) -> bool {
        if !validate_json_schema_value(&self.parameters, args, "").is_empty() {
            return false;
        }
        self.is_concurrency_safe
            .as_ref()
            .is_some_and(|classifier| classifier(args))
    }

    fn present_call(&self, args: &Value) -> Option<Value> {
        if !validate_json_schema_value(&self.parameters, args, "").is_empty() {
            return None;
        }
        self.present_call.as_ref().and_then(|present| present(args))
    }

    fn present_result(&self, args: &Value, result: &ToolResult) -> Option<Value> {
        if !validate_json_schema_value(&self.parameters, args, "").is_empty() {
            return None;
        }
        self.present_result
            .as_ref()
            .and_then(|present| present(args, result))
    }
}

/// Define a test fixture that deliberately uses its content blocks as the canonical JSON value.
///
/// Runtime behavior mirrors `defineTool({ ...options, output: { schema: array-of-json,
/// render: identity }, execute })`, including argument validation, soft presenter fallback,
/// timeout validation, and pass-through execution/finalization hooks. Rust reports the
/// TypeScript synchronous throws as `Err`.
pub fn define_content_tool_fixture(
    options: ContentToolFixtureOptions,
) -> Result<ContentToolFixture, ToolFixtureError> {
    if let Some(timeout_ms) = options.timeout_ms
        && (!timeout_ms.is_finite() || timeout_ms <= 0.0)
    {
        return Err(ToolFixtureError::plain(format!(
            "defineTool({}): timeoutMs must be a positive finite number",
            options.name
        )));
    }
    let parameters =
        parameter_schema_spec_to_json_schema(&options.parameters).map_err(schema_error)?;
    let output_schema =
        value_schema_spec_to_json_schema(&content_value_author_schema()).map_err(schema_error)?;
    Ok(ContentToolFixture {
        name: options.name,
        description: options.description,
        parameters,
        output_schema,
        execute: options.execute,
        defer_loading: options.defer_loading,
        timeout_ms: options.timeout_ms,
        is_concurrency_safe: options.is_concurrency_safe,
        project_content: options.project_content,
        finalize_content: options.finalize_content,
        present_call: options.present_call,
        present_result: options.present_result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn content_output_schema_compiles_json_items_to_unconstrained_items() {
        let fixture = define_content_tool_fixture(ContentToolFixtureOptions::new(
            "echo",
            "echo",
            json!({}),
            |_args, _exec| async { Ok(vec![ContentBlock::Text { text: "ok".into() }]) },
        ))
        .unwrap();
        assert_eq!(
            fixture.output_schema(),
            &json!({ "type": "array", "items": {} })
        );
    }

    #[test]
    fn invalid_timeout_uses_define_tool_message() {
        let mut options =
            ContentToolFixtureOptions::new("bad", "bad", json!({}), |_args, _exec| async {
                Ok(vec![])
            });
        options.timeout_ms = Some(0.0);
        let error = define_content_tool_fixture(options).unwrap_err();
        assert_eq!(
            error.message,
            "defineTool(bad): timeoutMs must be a positive finite number"
        );
    }
}
