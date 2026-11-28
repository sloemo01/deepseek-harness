use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub type_name: String,
    #[serde(default)]
    pub text: String,
}

/// Product providers accept only text blocks in their one-shot prompt. This
/// mirrors the TypeScript boundary: non-text model content is a start-time failure,
/// not silently dropped context.
pub fn text_task(prompt: &[ContentBlock]) -> Result<String, String> {
    let mut parts = Vec::new();
    for block in prompt {
        if block.type_name != "text" {
            return Err(format!(
                "product subagent prompts accept text only, got {}",
                block.type_name
            ));
        }
        parts.push(block.text.clone());
    }
    Ok(parts.join(
        "
",
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureCategory {
    Limit,
    ProductError,
    InvalidResult,
    Process,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureFacts {
    pub stage: &'static str,
    pub category: FailureCategory,
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
}

pub fn failure_diagnostic(product: &str, facts: &FailureFacts) -> String {
    let mut fields = vec![
        format!("product: {product}"),
        format!("stage: {}", facts.stage),
        format!("category: {:?}", facts.category)
            .to_ascii_lowercase()
            .replace('_', "-"),
    ];
    if let Some(code) = facts.exit_code {
        fields.push(format!("exit code: {code}"));
    }
    if let Some(signal) = &facts.signal {
        fields.push(format!("signal: {signal}"));
    }
    format!("Product subagent failure ({})", fields.join("; "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductFailure {
    pub facts: FailureFacts,
    pub message: String,
}
impl std::fmt::Display for ProductFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for ProductFailure {}

pub fn positive_finite_ms(owner: &str, field: &str, value: u64) -> Result<(), String> {
    if value == 0 {
        return Err(format!("{owner}: {field} must be positive and finite"));
    }
    if value > 2_147_483_647 {
        return Err(format!(
            "{owner}: {field} must be no greater than 2147483647"
        ));
    }
    Ok(())
}

pub const DEFAULT_DISPOSE_GRACE_MS: u64 = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CodexPermissionMode {
    #[default]
    Never,
    ApproveForMe,
    DangerouslyBypassApprovalsAndSandbox,
}
impl CodexPermissionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::ApproveForMe => "approve-for-me",
            Self::DangerouslyBypassApprovalsAndSandbox => {
                "dangerously-bypass-approvals-and-sandbox"
            }
        }
    }
    /// Thread-start permission parameters of the Codex app-server protocol.
    pub fn thread_params(self) -> Value {
        match self {
            Self::Never => serde_json::json!({"approvalPolicy":"never"}),
            Self::ApproveForMe => {
                serde_json::json!({"approvalPolicy":"on-request","approvalsReviewer":"auto_review","sandbox":"workspace-write"})
            }
            Self::DangerouslyBypassApprovalsAndSandbox => {
                serde_json::json!({"approvalPolicy":"never","sandbox":"danger-full-access"})
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireCategory {
    Limit,
    AccessPolicy,
    Service,
    Transport,
    ProductError,
    InvalidResult,
    Unknown,
}

/// Classify the product-owned `codexErrorInfo` failure vocabulary.
pub fn failure_info(turn: &Value) -> (WireCategory, Option<u16>) {
    if turn.get("status").and_then(Value::as_str) != Some("failed") {
        return (WireCategory::Unknown, None);
    }
    let info = turn.pointer("/error/codexErrorInfo");
    let Some(info) = info else {
        return (WireCategory::Unknown, None);
    };
    if let Some(name) = info.as_str() {
        return (
            match name {
                "contextWindowExceeded" | "sessionBudgetExceeded" | "usageLimitExceeded" => {
                    WireCategory::Limit
                }
                "serverOverloaded" | "internalServerError" => WireCategory::Service,
                "cyberPolicy" | "misalignmentPolicyViolation" | "unauthorized" | "sandboxError" => {
                    WireCategory::AccessPolicy
                }
                "badRequest" | "threadRollbackFailed" | "other" => WireCategory::ProductError,
                _ => WireCategory::Unknown,
            },
            None,
        );
    }
    let Some(obj) = info.as_object() else {
        return (WireCategory::Unknown, None);
    };
    if obj.len() != 1 {
        return (WireCategory::Unknown, None);
    }
    let (key, detail) = obj.iter().next().unwrap();
    let status = detail
        .get("httpStatusCode")
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok());
    match key.as_str() {
        "httpConnectionFailed"
        | "responseStreamConnectionFailed"
        | "responseStreamDisconnected"
        | "responseTooManyFailedAttempts" => (WireCategory::Transport, status),
        "activeTurnNotSteerable" => (WireCategory::ProductError, None),
        _ => (WireCategory::Unknown, None),
    }
}

/// Pick the terminal answer exactly as the wire does: final agent-message item
/// beats a completed-item partial answer; unphased text is the compatibility fallback.
pub fn terminal_answer(
    final_answer: Option<&str>,
    partial_answer: Option<&str>,
    unphased: Option<&str>,
) -> Option<String> {
    final_answer
        .or(partial_answer)
        .or(unphased)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

pub fn unattended_decision(available: &Value) -> Result<&'static str, String> {
    if available.is_null() {
        return Ok("decline");
    }
    let values = available.as_array().ok_or_else(|| {
        "subagent-codex: app-server offered no unattended approval decision".to_string()
    })?;
    if values.iter().any(|v| v == "cancel") {
        return Ok("cancel");
    }
    if values.iter().any(|v| v == "decline") {
        return Ok("decline");
    }
    Err("subagent-codex: app-server offered no unattended approval decision".into())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "provider")]
    pub provider_name: String,
    pub model: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub permission_mode: CodexPermissionMode,
    #[serde(default = "grace")]
    pub dispose_grace_ms: u64,
}
fn provider() -> String {
    "codex".into()
}
fn grace() -> u64 {
    DEFAULT_DISPOSE_GRACE_MS
}
impl Default for Config {
    fn default() -> Self {
        Self {
            provider_name: provider(),
            model: None,
            env: Default::default(),
            permission_mode: Default::default(),
            dispose_grace_ms: grace(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), String> {
        positive_finite_ms("subagent-codex", "disposeGraceMs", self.dispose_grace_ms)
    }
}

pub fn unattended_diagnostic(
    mode: CodexPermissionMode,
    request: &str,
    decision: &str,
    reason: &str,
) -> String {
    format!(
        "Codex unattended decision (mode: {}; request: {request}; decision: {decision}): {reason}",
        mode.as_str()
    )
}
