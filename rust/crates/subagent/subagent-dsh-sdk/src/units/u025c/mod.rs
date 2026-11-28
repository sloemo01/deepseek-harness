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

/// DSH SDK child provider: uses a nested harness as an opaque one-shot process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "provider")]
    pub provider_name: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "grace")]
    pub dispose_grace_ms: u64,
}
fn provider() -> String {
    "dsh".into()
}
fn grace() -> u64 {
    3_000
}
impl Default for Config {
    fn default() -> Self {
        Self {
            provider_name: provider(),
            profile: None,
            env: Default::default(),
            dispose_grace_ms: grace(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), String> {
        positive_finite_ms("subagent-dsh-sdk", "disposeGraceMs", self.dispose_grace_ms)
    }
}

pub fn startup_failure() -> ProductFailure {
    let facts = FailureFacts {
        stage: "child-start",
        category: FailureCategory::Unknown,
        exit_code: None,
        signal: None,
    };
    let message = format!(
        "subagent-dsh-sdk: {}",
        failure_diagnostic("DeepSeek Harness", &facts)
    );
    ProductFailure { facts, message }
}

/// Nested harness JSON-RPC events use `session/event`; final one-shot output is
/// the terminal assistant text. Status/error notifications never count as success.
pub fn terminal_assistant_text(events: &[Value]) -> Result<String, ProductFailure> {
    let mut answer = String::new();
    for event in events {
        let ty = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if ty == "assistant/message" {
            if let Some(t) = event.pointer("/data/text").and_then(Value::as_str) {
                answer.push_str(t)
            }
        }
        if ty == "error" {
            return invalid_result("nested session emitted error");
        }
    }
    if answer.trim().is_empty() {
        return invalid_result("nested session produced no assistant text");
    }
    Ok(answer)
}
fn invalid_result(reason: &str) -> Result<String, ProductFailure> {
    let facts = FailureFacts {
        stage: "run",
        category: FailureCategory::InvalidResult,
        exit_code: None,
        signal: None,
    };
    Err(ProductFailure {
        message: format!(
            "subagent-dsh-sdk: {} ({reason})",
            failure_diagnostic("DeepSeek Harness", &facts)
        ),
        facts,
    })
}
