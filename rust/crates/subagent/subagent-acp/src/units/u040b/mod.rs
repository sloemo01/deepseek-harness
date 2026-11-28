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

/// ACP provider modes are fixed protocol versions, while startup and process
/// failures are hidden behind product facts at the subagent boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "provider")]
    pub provider_name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "grace")]
    pub dispose_grace_ms: u64,
}
fn provider() -> String {
    "acp".into()
}
fn grace() -> u64 {
    3_000
}
impl Default for Config {
    fn default() -> Self {
        Self {
            provider_name: provider(),
            command: "acp".into(),
            args: vec![],
            env: Default::default(),
            dispose_grace_ms: grace(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("subagent-acp: command must be non-empty".into());
        }
        positive_finite_ms("subagent-acp", "disposeGraceMs", self.dispose_grace_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub client_capabilities: Value,
}
pub fn initialize_request(cwd: &str) -> Value {
    serde_json::json!({"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false},"clientInfo":{"name":"deepseek-harness","version":"rust"},"cwd":cwd})
}

pub fn startup_failure() -> ProductFailure {
    let facts = FailureFacts {
        stage: "process-start",
        category: FailureCategory::Unknown,
        exit_code: None,
        signal: None,
    };
    let message = format!("subagent-acp: {}", failure_diagnostic("ACP", &facts));
    ProductFailure { facts, message }
}

/// ACP one-shot completion accepts a non-empty `stopReason` and concatenated
/// text content; malformed terminal notifications are invalid results.
pub fn terminal_result(notification: &Value) -> Result<String, ProductFailure> {
    let stop = notification
        .pointer("/params/update/stopReason")
        .or_else(|| notification.pointer("/params/stopReason"))
        .and_then(Value::as_str);
    let text = notification
        .pointer("/params/update/content")
        .or_else(|| notification.pointer("/params/content"));
    if stop.is_none() {
        return invalid_result("terminal notification missing stopReason");
    }
    let Some(items) = text.and_then(Value::as_array) else {
        return invalid_result("terminal notification missing content");
    };
    let mut out = String::new();
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("text") {
            out.push_str(item.get("text").and_then(Value::as_str).unwrap_or_default())
        }
    }
    if out.is_empty() {
        return invalid_result("terminal notification contained no text answer");
    }
    Ok(out)
}
fn invalid_result(reason: &str) -> Result<String, ProductFailure> {
    let facts = FailureFacts {
        stage: "turn",
        category: FailureCategory::InvalidResult,
        exit_code: None,
        signal: None,
    };
    Err(ProductFailure {
        message: format!(
            "subagent-acp: {} ({reason})",
            failure_diagnostic("ACP", &facts)
        ),
        facts,
    })
}
