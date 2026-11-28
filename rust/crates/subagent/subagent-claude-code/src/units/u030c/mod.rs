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
pub const CLAUDE_CODE_PERMISSION_MODES: [&str; 5] = [
    "dontAsk",
    "acceptEdits",
    "auto",
    "plan",
    "bypassPermissions",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ClaudeCodePermissionMode {
    #[default]
    #[serde(rename = "dontAsk")]
    DontAsk,
    #[serde(rename = "acceptEdits")]
    AcceptEdits,
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "plan")]
    Plan,
    #[serde(rename = "bypassPermissions")]
    BypassPermissions,
}
impl ClaudeCodePermissionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DontAsk => "dontAsk",
            Self::AcceptEdits => "acceptEdits",
            Self::Auto => "auto",
            Self::Plan => "plan",
            Self::BypassPermissions => "bypassPermissions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "provider")]
    pub provider_name: String,
    pub model: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub permission_mode: ClaudeCodePermissionMode,
    #[serde(default = "grace")]
    pub dispose_grace_ms: u64,
}
fn provider() -> String {
    "claude-code".into()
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
        positive_finite_ms(
            "subagent-claude-code",
            "disposeGraceMs",
            self.dispose_grace_ms,
        )
    }
}

/// Fixed safe startup failure; host details remain only on an internal cause chain.
pub fn startup_failure() -> ProductFailure {
    let facts = FailureFacts {
        stage: "query-start",
        category: FailureCategory::Unknown,
        exit_code: None,
        signal: None,
    };
    let message = format!(
        "subagent-claude-code: {}",
        failure_diagnostic("Claude Code", &facts)
    );
    ProductFailure { facts, message }
}

/// Official SDK result validation. Only a strict successful result completes;
/// every error subtype is classified and exposed as a product failure.
pub fn successful_result(message: &Value) -> Result<String, ProductFailure> {
    let ty = message.get("type").and_then(Value::as_str);
    let subtype = message
        .get("subtype")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let result = message
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if ty == Some("result") && subtype == "success" && !result.is_empty() {
        return Ok(result.into());
    }
    let category = match subtype {
        "error_max_turns" | "error_max_budget_usd" | "error_max_structured_output_retries" => {
            FailureCategory::Limit
        }
        "error_during_execution" => FailureCategory::ProductError,
        _ => FailureCategory::Unknown,
    };
    let facts = FailureFacts {
        stage: "query-run",
        category,
        exit_code: None,
        signal: None,
    };
    let message = format!(
        "subagent-claude-code: {}",
        failure_diagnostic("Claude Code", &facts)
    );
    Err(ProductFailure { facts, message })
}

/// Exact unattended diagnostic vocabulary used in host logs and failure causes.
pub fn unattended_diagnostic(
    mode: ClaudeCodePermissionMode,
    request: &str,
    decision: &str,
    reason: &str,
) -> String {
    format!(
        "Claude Code unattended decision (mode: {}; request: {request}; decision: {decision}): {reason}",
        mode.as_str()
    )
}
