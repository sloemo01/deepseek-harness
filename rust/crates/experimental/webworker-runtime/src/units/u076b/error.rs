//! Node-shaped structured errors shared by the worker compatibility surfaces.

use serde_json::Value;

/// Error object shape consumer code inspects (`name`, `code`, `cause`, and the
/// assertion metadata Node publishes on `AssertionError`).
#[derive(Debug, Clone, PartialEq)]
pub struct NodeError {
    pub name: String,
    pub message: String,
    pub code: Option<String>,
    pub cause: Option<Value>,
    pub actual: Option<Value>,
    pub expected: Option<Value>,
    pub operator: Option<String>,
    pub generated_message: Option<bool>,
}

impl NodeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            name: "Error".into(),
            message: message.into(),
            code: None,
            cause: None,
            actual: None,
            expected: None,
            operator: None,
            generated_message: None,
        }
    }

    pub fn type_error(message: impl Into<String>) -> Self {
        let mut error = Self::new(message);
        error.name = "TypeError".into();
        error
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn with_cause(mut self, cause: Value) -> Self {
        self.cause = Some(cause);
        self
    }
}

impl std::fmt::Display for NodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for NodeError {}

pub const FEATURE_UNAVAILABLE_ON_PLATFORM: &str = "ERR_FEATURE_UNAVAILABLE_ON_PLATFORM";

/// The exact refusal every replaced worker surface reports. The browser oracle
/// also writes this line to the console before throwing; native Rust keeps the
/// message structured, and tracing/logging integration belongs to the caller.
pub fn not_available_error(module: &str, symbol: &str) -> NodeError {
    let message = format!("web-preview: {module}.{symbol} is not available in the worker host");
    // The browser oracle writes the refusal to the console before throwing because
    // callers frequently swallow the later error far from its cause.
    dsh_prelude::tracing::error!("{message}");
    NodeError::new(message).with_code(FEATURE_UNAVAILABLE_ON_PLATFORM)
}

/// Build the throwing stand-in used for a replaced structural export. Rust
/// cannot represent the oracle's universal function/class type, so the closure
/// produces the exact error each invocation or construction would throw.
pub fn not_implemented_fail(
    module: impl Into<String>,
    symbol: impl Into<String>,
) -> impl Fn() -> NodeError {
    let module = module.into();
    let symbol = symbol.into();
    move || not_available_error(&module, &symbol)
}

/// Convenience helper used at the point where a replaced function would throw.
pub fn unavailable<T>(module: &str, symbol: &str) -> Result<T, NodeError> {
    Err(not_available_error(module, symbol))
}

/// `AbortError` shape shared by abortable builtin APIs.
pub fn abort_error(reason: Option<Value>) -> NodeError {
    let mut error = NodeError::new("The operation was aborted").with_code("ABORT_ERR");
    error.name = "AbortError".into();
    if let Some(reason) = reason {
        error.cause = Some(reason);
    }
    error
}

/// Assertion error produced by `assert/strict`'s `ok` for a falsy value.
pub fn assertion_error(value: Value, message: Option<&str>) -> NodeError {
    let generated = message.is_none();
    let mut error = NodeError::new(
        message
            .unwrap_or("The expression evaluated to a falsy value.")
            .to_owned(),
    )
    .with_code("ERR_ASSERTION");
    error.name = "AssertionError".into();
    error.actual = Some(value);
    error.expected = Some(Value::Bool(true));
    error.operator = Some("==".into());
    error.generated_message = Some(generated);
    error
}

/// Truthiness following JavaScript for the JSON value domain: `false`, `null`,
/// numeric zero/NaN, and the empty string are falsy.
pub fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|number| number != 0.0 && !number.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) | Value::Bool(true) => true,
    }
}

/// `assert.ok`: preserve an explicitly supplied error externally in native
/// callers; this JSON-facing form constructs Node's assertion shape.
pub fn assert_ok(value: &Value, message: Option<&str>) -> Result<(), NodeError> {
    if js_truthy(value) {
        Ok(())
    } else {
        Err(assertion_error(value.clone(), message))
    }
}
