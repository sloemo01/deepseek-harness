//! Child-scoped structured-output capture state machine.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::Value;

use crate::units::u021a::error::{SubagentError, SubagentErrorCode};

/// The model-facing tool name a structured child must call to finish.
pub const STRUCTURED_OUTPUT_TOOL: &str = "structured_output";

/// The instruction registered as the child's trailing scoped prompt section.
pub const STRUCTURED_OUTPUT_INSTRUCTION: &str = "When you have your final answer, you MUST report it by calling the `structured_output` tool with arguments matching its parameter schema exactly. Do not finish with a plain text answer: only the tool call counts as your result.";

/// Model-facing output text of the capture tool.
pub const STRUCTURED_OUTPUT_RECORDED_TEXT: &str = "Structured output recorded.";

#[derive(Debug, Default)]
struct StructuredState {
    staged: HashMap<u64, Value>,
    pending: Option<(u64, Value)>,
    captured: Option<Value>,
}

/// Live structured-output attachment. Cloning shares the same child-scoped state.
#[derive(Clone, Debug, Default)]
pub struct StructuredAttachment {
    state: Arc<Mutex<StructuredState>>,
}

impl StructuredAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stage one schema-validated tool execution. Staging closes input until
    /// the execution's authoritative result commits or discards the capture.
    pub fn stage(
        &self,
        execution_id: u64,
        value: Value,
        can_complete: bool,
    ) -> Result<(), SubagentError> {
        if !can_complete {
            return Err(SubagentError::new(
                "Process pending messages before submitting structured output.",
                SubagentErrorCode::StructuredOutputPendingInput,
            ));
        }
        self.state
            .lock()
            .expect("structured state poisoned")
            .staged
            .insert(execution_id, value);
        Ok(())
    }

    /// Observe the authoritative result of the structured-output tool itself.
    /// A nested success waits for its enclosing transport execution.
    pub fn finish_structured_execution(
        &self,
        execution_id: u64,
        parent_token: Option<u64>,
        is_error: bool,
    ) {
        let mut state = self.state.lock().expect("structured state poisoned");
        let Some(value) = state.staged.remove(&execution_id) else {
            return;
        };
        if is_error {
            return;
        }
        match parent_token {
            None => {
                if state.captured.is_none() {
                    state.captured = Some(value);
                }
            }
            Some(parent) => {
                if state.captured.is_none() && state.pending.is_none() {
                    state.pending = Some((parent, value));
                }
            }
        }
    }

    /// Observe the authoritative result of any enclosing execution. Only a
    /// successful enclosing result commits a nested capture.
    pub fn finish_enclosing_execution(&self, token: u64, is_error: bool) {
        let mut state = self.state.lock().expect("structured state poisoned");
        let Some((parent, value)) = state.pending.clone() else {
            return;
        };
        if parent != token {
            return;
        }
        state.pending = None;
        if !is_error && state.captured.is_none() {
            state.captured = Some(value);
        }
    }

    /// Monotonic terminal tool guard: after staging, no tool executes until a
    /// failed result reopens input; after capture, closure is permanent.
    pub fn guard_reason(&self, tool_name: &str) -> Option<String> {
        let state = self.state.lock().expect("structured state poisoned");
        if state.captured.is_none() && state.pending.is_none() {
            None
        } else {
            Some(format!(
                "structured output already recorded: the run is complete, so `{tool_name}` is not executed"
            ))
        }
    }

    /// Whether the activation can accept another message.
    pub fn accepts_input(&self) -> bool {
        let state = self.state.lock().expect("structured state poisoned");
        state.staged.is_empty() && state.pending.is_none() && state.captured.is_none()
    }

    /// The committed captured value, once accepted by the authoritative final result.
    pub fn captured(&self) -> Option<Value> {
        self.state
            .lock()
            .expect("structured state poisoned")
            .captured
            .clone()
    }
}

fn schema_type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn validate_value(schema: &Value, value: &Value, path: &str, violations: &mut Vec<String>) {
    if let Some(expected) = schema.get("type").and_then(Value::as_str)
        && !schema_type_matches(expected, value)
    {
        violations.push(format!("{path}: expected {expected}"));
        return;
    }
    if let Some(expected_const) = schema.get("const")
        && value != expected_const
    {
        violations.push(format!("{path}: must equal the schema const"));
    }
    if let Some(object) = value.as_object() {
        let empty = dsh_prelude::serde_json::Map::new();
        let properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        for required in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !object.contains_key(required) {
                violations.push(format!("{path}: missing required property {required}"));
            }
        }
        for (key, item) in object {
            if let Some(property_schema) = properties.get(key) {
                validate_value(property_schema, item, &format!("{path}.{key}"), violations);
            } else if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                violations.push(format!("{path}: additional property {key} is not allowed"));
            }
        }
    }
}

/// Validate a value against the object-schema subset needed by structured output.
/// This local validator is deliberately conservative and returns human-readable
/// violation paths in schema traversal order.
pub fn validate_object_json_schema_value(schema: &Value, value: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    validate_value(schema, value, "$", &mut violations);
    violations
}

/// Validate then stage one capture, mirroring the capture tool body.
pub fn execute_structured_output(
    attachment: &StructuredAttachment,
    schema: &Value,
    execution_id: u64,
    value: Value,
    can_complete: bool,
) -> Result<(), Vec<String>> {
    let violations = validate_object_json_schema_value(schema, &value);
    if !violations.is_empty() {
        return Err(violations);
    }
    attachment
        .stage(execution_id, value, can_complete)
        .map_err(|error| vec![error.message])
}

/// Names referenced by the scoped registration. Kept as an ordered set so tests
/// can prove no registration residue remains after disposal integration.
pub fn structured_registration_names() -> HashSet<&'static str> {
    HashSet::from([STRUCTURED_OUTPUT_TOOL, "tool:structured_output"])
}
