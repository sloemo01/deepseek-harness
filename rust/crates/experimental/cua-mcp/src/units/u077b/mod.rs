//! One MCP connection projected onto one DSH Agent that runs Computer Use programs.

use std::collections::VecDeque;

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json, thiserror,
};

pub const MCP_SERVER_NAME: &str = "dsh_cua";
pub const PROGRAM_TOOL: &str = "cua_run_code";
pub const REFERENCE_TOOL: &str = "cua_get_api_reference";
pub const RESET_TOOL: &str = "cua_reset";
pub const ESCALATION_FIELDS: [&str; 2] = ["sandbox_permissions", "justification"];
pub const NO_PROVIDER: &str = "Computer Use is not available on this Host: the cua-mcp profile has no active CUA provider. Providers exist for macOS and native Windows; on those Hosts the server's stderr names why the provider did not start.";
pub const INSTRUCTIONS: &str = "DeepSeek Harness Computer Use: observe and operate desktop applications on this machine. Start every conversation by calling cua_get_api_reference: it returns the complete cua API reference, and programs written without it guess the API wrong. Then call cua_run_code with a TypeScript program that uses the global cua object; program state persists across calls on this connection. A call may ask the user for application or pointer consent before it proceeds. Call cua_reset to discard program state.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsentMode {
    Allow,
    Elicit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskQuestionItem {
    pub id: String,
    pub question: String,
    pub detail: Option<String>,
    pub options: Vec<String>,
    pub approval_intent: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskQuestionAnswer {
    pub id: String,
    pub selected: Vec<String>,
}

/// Answer one CUA approval question without a human: the label its intent approves.
pub fn approve_all(questions: &[AskQuestionItem]) -> Option<Vec<AskQuestionAnswer>> {
    let mut answers = Vec::with_capacity(questions.len());
    for question in questions {
        let (approve, _) = question.approval_intent.as_ref()?;
        answers.push(AskQuestionAnswer {
            id: question.id.clone(),
            selected: vec![approve.clone()],
        });
    }
    Some(answers)
}

#[derive(Debug, thiserror::Error)]
pub enum ConsentError {
    #[error(
        "The connected MCP client does not support elicitation, so nobody can grant this request; start the server with DSH_CUA_CONSENT=allow to grant application and pointer access without a human"
    )]
    Unsupported,
    #[error("The MCP client accepted the consent request without one of the offered answers: {0}")]
    InvalidDecision(String),
    #[error("The MCP client declined the request")]
    Declined,
    #[error("The MCP client cancelled the request")]
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElicitAction {
    Accept,
    Decline,
    Cancel,
}

/// Translate one MCP elicitation outcome to a user-questions answer.
pub fn translate_elicitation(
    question: &AskQuestionItem,
    supported: bool,
    action: ElicitAction,
    decision: Option<&str>,
) -> Result<AskQuestionAnswer, ConsentError> {
    if !supported {
        return Err(ConsentError::Unsupported);
    }
    match action {
        ElicitAction::Accept => {
            let Some(decision) = decision else {
                return Err(ConsentError::InvalidDecision(
                    serde_json::to_string(&question.options).expect("labels serialize"),
                ));
            };
            if !question.options.iter().any(|label| label == decision) {
                return Err(ConsentError::InvalidDecision(
                    serde_json::to_string(&question.options).expect("labels serialize"),
                ));
            }
            Ok(AskQuestionAnswer {
                id: question.id.clone(),
                selected: vec![decision.to_owned()],
            })
        }
        ElicitAction::Decline => match &question.approval_intent {
            Some((_, reject)) => Ok(AskQuestionAnswer {
                id: question.id.clone(),
                selected: vec![reject.clone()],
            }),
            None => Err(ConsentError::Declined),
        },
        ElicitAction::Cancel => Err(ConsentError::Cancelled),
    }
}

/// Remove the sandbox escalation fields which no MCP connection may supply.
pub fn project_program_tool_schema(schema: &serde_json::Value) -> serde_json::Value {
    let mut projected = schema.clone();
    if let Some(properties) = projected
        .get_mut("properties")
        .and_then(serde_json::Value::as_object_mut)
    {
        for field in ESCALATION_FIELDS {
            properties.remove(field);
        }
    }
    if let Some(required) = projected
        .get_mut("required")
        .and_then(serde_json::Value::as_array_mut)
    {
        required.retain(|field| {
            field
                .as_str()
                .is_some_and(|field| !ESCALATION_FIELDS.contains(&field))
        });
    }
    projected
}

/// Whether an MCP call may reach the program executor.
pub fn validate_program_arguments(
    arguments: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    for field in ESCALATION_FIELDS {
        if arguments.contains_key(field) {
            return Err(format!(
                "The MCP computer-use profile does not permit {field}; sandbox escalation is unavailable on this connection"
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentBlockProjection {
    Text(String),
    Image { attachment_id: String },
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolExecutionProjection {
    pub is_error: bool,
    pub error_message: Option<String>,
    pub blocks: Vec<ContentBlockProjection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpContent {
    Text(String),
    ImageBase64 { data: String, mime_type: String },
}

/// Project result content before attachment delivery. Failure rendering drops DSH's
/// duplicate `Error: ` prefix because `isError` already marks the MCP result.
pub fn project_tool_content(result: &ToolExecutionProjection) -> Vec<ContentBlockProjection> {
    result
        .blocks
        .iter()
        .map(|block| match block {
            ContentBlockProjection::Text(text) => {
                let replacement = result.error_message.as_ref().and_then(|failure| {
                    let prefixed = format!("Error: {failure}");
                    (result.is_error && *text == prefixed).then(|| failure.clone())
                });
                ContentBlockProjection::Text(replacement.unwrap_or_else(|| text.clone()))
            }
            other => other.clone(),
        })
        .collect()
}

pub fn omitted_content(kind: &str) -> McpContent {
    McpContent::Text(format!("[{kind} content omitted]"))
}

/// Serialize ordinary calls but allow concurrent reset requests to share one release.
pub struct CuaMcpCallQueue {
    tail: VecDeque<String>,
    reset_active: bool,
}
impl CuaMcpCallQueue {
    pub fn new() -> Self {
        Self {
            tail: VecDeque::new(),
            reset_active: false,
        }
    }
    pub fn admission_order(&mut self, id: &str, reset: bool) -> usize {
        if reset && self.reset_active {
            return self.tail.len();
        }
        if reset {
            self.reset_active = true;
        }
        self.tail.push_back(id.to_owned());
        self.tail.len() - 1
    }
    pub fn finish(&mut self, id: &str) {
        if self.tail.front().is_some_and(|front| front == id) {
            self.tail.pop_front();
        }
        if self.tail.is_empty() {
            self.reset_active = false;
        }
    }
}
impl Default for CuaMcpCallQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escalation_fields_are_removed() {
        let schema = serde_json::json!({"properties":{"code":{},"sandbox_permissions":{}},"required":["code","sandbox_permissions"]});
        let projected = project_program_tool_schema(&schema);
        assert!(projected["properties"].get("sandbox_permissions").is_none());
        assert_eq!(projected["required"], serde_json::json!(["code"]));
    }
}
