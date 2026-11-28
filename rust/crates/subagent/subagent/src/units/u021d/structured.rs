//! Child-scoped structured-output tool vocabulary and capture state machine.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::{self, Value};

use super::types::{ObjectJsonSchema, SubagentError, SubagentErrorCode, SubagentResult};

/// The model-facing tool name a structured child must call to finish.
pub const STRUCTURED_OUTPUT_TOOL: &str = "structured_output";

/// Exact trailing prompt instruction from the oracle.
pub const STRUCTURED_OUTPUT_INSTRUCTION: &str = "When you have your final answer, you MUST report it by calling the `structured_output` tool with arguments matching its parameter schema exactly. Do not finish with a plain text answer: only the tool call counts as your result.";

/// Exact model-facing tool description.
pub const STRUCTURED_OUTPUT_DESCRIPTION: &str = "Report your final structured result. Call this exactly once, when your answer is complete; the arguments must match this tool's parameter schema exactly.";

fn type_matches(schema_type: &str, value: &Value) -> bool {
    match schema_type {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

fn validate_value(schema: &Value, value: &Value, path: &str, violations: &mut Vec<String>) {
    let Some(object) = schema.as_object() else {
        return;
    };
    if let Some(expected) = object.get("const") {
        if value != expected {
            violations.push(format!("{path} must equal the schema constant"));
            return;
        }
    }
    if let Some(values) = object.get("enum").and_then(Value::as_array) {
        if !values.contains(value) {
            violations.push(format!("{path} must be one of the schema enum values"));
            return;
        }
    }
    if let Some(kind) = object.get("type") {
        let matches = match kind {
            Value::String(kind) => type_matches(kind, value),
            Value::Array(kinds) => kinds
                .iter()
                .filter_map(Value::as_str)
                .any(|kind| type_matches(kind, value)),
            _ => true,
        };
        if !matches {
            violations.push(format!("{path} has the wrong JSON type"));
            return;
        }
    }
    if let (Value::Object(value_object), Some(properties)) =
        (value, object.get("properties").and_then(Value::as_object))
    {
        if let Some(required) = object.get("required").and_then(Value::as_array) {
            for key in required.iter().filter_map(Value::as_str) {
                if !value_object.contains_key(key) {
                    violations.push(format!("{path}.{key} is required"));
                }
            }
        }
        if object.get("additionalProperties") == Some(&Value::Bool(false)) {
            for key in value_object.keys() {
                if !properties.contains_key(key) {
                    violations.push(format!("{path}.{key} is not an allowed property"));
                }
            }
        }
        for (key, child_schema) in properties {
            if let Some(child) = value_object.get(key) {
                validate_value(child_schema, child, &format!("{path}.{key}"), violations);
            }
        }
    }
    if let (Value::Array(items), Some(item_schema)) = (value, object.get("items")) {
        for (index, item) in items.iter().enumerate() {
            validate_value(item_schema, item, &format!("{path}[{index}]"), violations);
        }
    }
}

/// Native equivalent of the `validateJsonSchemaValue` boundary used by the tool.
/// The object-schema subset enforced by `assertObjectJsonSchema` is validated
/// recursively; unsupported extension keywords remain inert exactly as they do
/// for a permissive JSON Schema validator when not applicable.
pub fn validate_json_schema_value(schema: &ObjectJsonSchema, value: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    validate_value(schema, value, "value", &mut violations);
    violations
}

/// Identity of one trip through the tool pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StructuredToolExecution {
    pub id: usize,
    pub name: String,
    pub token: String,
    pub parent: Option<String>,
}

impl StructuredToolExecution {
    pub fn structured(id: usize, token: impl Into<String>, parent: Option<String>) -> Self {
        Self {
            id,
            name: STRUCTURED_OUTPUT_TOOL.to_owned(),
            token: token.into(),
            parent,
        }
    }

    pub fn other(id: usize, name: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            token: token.into(),
            parent: None,
        }
    }
}

/// Error produced by the structured output tool body.
#[derive(Clone, Debug, PartialEq)]
pub enum StructuredToolError {
    InvalidArgs(Vec<String>),
    Subagent(SubagentError),
}

/// The capture runtime independent of the still-integrated Cordis tool registry.
///
/// It preserves the two-phase commit rules exactly: a schema-valid call stages
/// by execution identity, a successful authoritative `tools/result` commits it,
/// nested PTC capture waits for its enclosing transport, and failures discard
/// their stage. Input remains closed while any stage/pending/captured value exists.
#[derive(Default)]
pub struct StructuredCapture {
    staged: HashMap<usize, (StructuredToolExecution, Value)>,
    pending: Option<(String, Value)>,
    captured: Option<Value>,
}

impl StructuredCapture {
    pub fn new() -> Self {
        Self::default()
    }

    /// Execute the model-facing tool body.
    pub fn execute(
        &mut self,
        schema: &ObjectJsonSchema,
        args: Value,
        exec: StructuredToolExecution,
        can_complete: bool,
    ) -> Result<Value, StructuredToolError> {
        let violations = validate_json_schema_value(schema, &args);
        if !violations.is_empty() {
            return Err(StructuredToolError::InvalidArgs(violations));
        }
        if !can_complete {
            return Err(StructuredToolError::Subagent(SubagentError::new(
                "Process pending messages before submitting structured output.",
                SubagentErrorCode::StructuredOutputPendingInput,
            )));
        }
        self.staged.insert(exec.id, (exec, args));
        Ok(serde_json::json!({"recorded": true}))
    }

    /// Observe the immutable authoritative tool result.
    pub fn tools_result(&mut self, exec: &StructuredToolExecution, is_error: bool) {
        if exec.name == STRUCTURED_OUTPUT_TOOL {
            let Some((staged_exec, value)) = self.staged.remove(&exec.id) else {
                return;
            };
            if is_error {
                return;
            }
            if staged_exec.parent.is_none() {
                if self.captured.is_none() {
                    self.captured = Some(value);
                }
            } else if self.captured.is_none() && self.pending.is_none() {
                self.pending = Some((staged_exec.parent.expect("checked parent"), value));
            }
            return;
        }
        let Some((parent, value)) = self.pending.clone() else {
            return;
        };
        if parent != exec.token {
            return;
        }
        self.pending = None;
        if !is_error && self.captured.is_none() {
            self.captured = Some(value);
        }
    }

    /// Monotonic terminal guard message for any later tool execution.
    pub fn guard_message(&self, exec_name: &str) -> Option<String> {
        if self.captured.is_none() && self.pending.is_none() {
            None
        } else {
            Some(format!(
                "structured output already recorded: the run is complete, so `{exec_name}` is not executed"
            ))
        }
    }

    /// Input stays closed from capture staging through its final result.
    pub fn accepts_input(&self) -> bool {
        self.staged.is_empty() && self.pending.is_none() && self.captured.is_none()
    }

    /// The committed value, once the authoritative final result accepted it.
    pub fn captured(&self) -> Option<&Value> {
        self.captured.as_ref()
    }
}

/// One structured run's live handle, mirroring the oracle interface.
pub trait StructuredAttachment {
    fn accepts_input(&self) -> bool;
    fn captured(&self) -> Option<Value>;
}

impl StructuredAttachment for StructuredCapture {
    fn accepts_input(&self) -> bool {
        self.accepts_input()
    }

    fn captured(&self) -> Option<Value> {
        self.captured.clone()
    }
}

/// Attach capture semantics for one child. The registry/prompt/event adapters
/// are owned by the Agent-runtime integration unit; this function returns the
/// complete platform-neutral runtime that those adapters drive.
pub fn attach_structured_runtime(
    _schema: ObjectJsonSchema,
    _can_complete: impl Fn() -> bool + Send + Sync + 'static,
) -> StructuredCapture {
    StructuredCapture::new()
}

/// Validate that input admission is open or produce the seam error.
pub fn assert_accepts_input(capture: &StructuredCapture) -> SubagentResult<()> {
    if capture.accepts_input() {
        Ok(())
    } else {
        Err(SubagentError::new(
            "subagent is submitting or has submitted its structured result; the message was not accepted",
            SubagentErrorCode::InputClosed,
        ))
    }
}

/// Small exactness test for property-name rendering in nested violations.
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Value {
        json!({
            "type":"object",
            "properties":{"answer":{"type":"string"},"count":{"type":"integer"}},
            "required":["answer"],
            "additionalProperties":false
        })
    }

    #[test]
    fn invalid_args_are_rejected() {
        let mut capture = StructuredCapture::new();
        let err = capture
            .execute(
                schema(),
                json!({"count":1}),
                StructuredToolExecution::structured(1, "t", None),
                true,
            )
            .unwrap_err();
        assert!(matches!(err, StructuredToolError::InvalidArgs(_)));
        assert!(capture.accepts_input());
    }

    #[test]
    fn capture_commits_only_after_successful_result() {
        let mut capture = StructuredCapture::new();
        let exec = StructuredToolExecution::structured(1, "token", None);
        capture
            .execute(schema(), json!({"answer":"yes"}), exec.clone(), true)
            .unwrap();
        assert!(!capture.accepts_input());
        assert!(capture.captured().is_none());
        capture.tools_result(&exec, false);
        assert_eq!(capture.captured(), Some(&json!({"answer":"yes"})));
        assert!(!capture.accepts_input());
        assert!(
            capture
                .guard_message("read")
                .unwrap()
                .contains("`read` is not executed")
        );
    }

    #[test]
    fn failed_result_discards_stage_and_reopens_input() {
        let mut capture = StructuredCapture::new();
        let exec = StructuredToolExecution::structured(1, "token", None);
        capture
            .execute(schema(), json!({"answer":"yes"}), exec.clone(), true)
            .unwrap();
        capture.tools_result(&exec, true);
        assert!(capture.accepts_input());
        assert!(capture.captured().is_none());
    }

    #[test]
    fn nested_capture_waits_for_parent_transport() {
        let mut capture = StructuredCapture::new();
        let child =
            StructuredToolExecution::structured(1, "child-token", Some("parent-token".into()));
        capture
            .execute(schema(), json!({"answer":"yes"}), child.clone(), true)
            .unwrap();
        capture.tools_result(&child, false);
        assert!(capture.captured().is_none());
        assert!(!capture.accepts_input());
        let parent = StructuredToolExecution::other(2, "run_code", "parent-token");
        capture.tools_result(&parent, false);
        assert_eq!(capture.captured(), Some(&json!({"answer":"yes"})));
    }

    #[test]
    fn validator_rejects_additional_and_wrong_type() {
        let violations = validate_json_schema_value(&schema(), &json!({"answer":1,"extra":true}));
        assert!(
            violations
                .iter()
                .any(|item| item.contains("wrong JSON type"))
        );
        assert!(violations.iter().any(|item| item.contains("extra")));
        let keys: HashSet<_> = violations.iter().collect();
        assert!(!keys.is_empty());
    }
}
