use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::watch;

/// Content blocks crossing the shared subagent seam. Unknown members are
/// retained verbatim so non-text input is rejected rather than narrowed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub type_name: String,
    #[serde(default)]
    pub text: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            type_name: "text".into(),
            text: text.into(),
            extra: BTreeMap::new(),
        }
    }

    pub fn other(type_name: impl Into<String>) -> Self {
        Self {
            type_name: type_name.into(),
            text: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubagentStopReason {
    Completed,
    Aborted,
    Error,
    MaxTokens,
    Refusal,
}

impl SubagentStopReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Aborted => "aborted",
            Self::Error => "error",
            Self::MaxTokens => "max-tokens",
            Self::Refusal => "refusal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentResult {
    pub output: Vec<ContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    pub stop_reason: SubagentStopReason,
}

impl SubagentResult {
    pub fn new(output: Vec<ContentBlock>, stop_reason: SubagentStopReason) -> Self {
        Self {
            output,
            structured: None,
            diagnostic: None,
            stop_reason,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentCapabilities {
    pub agent_options: bool,
    pub agent_preset: bool,
    pub output_schema: bool,
    pub depth_limit: bool,
}

pub const NO_START_CAPABILITIES: SubagentCapabilities = SubagentCapabilities {
    agent_options: false,
    agent_preset: false,
    output_schema: false,
    depth_limit: false,
};

/// Node-compatible process outcome vocabulary. `signal` is the platform signal
/// name used by the TypeScript subprocess seam, not a numeric Unix signal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubprocessOutcome {
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbortReason {
    pub message: String,
    /// JavaScript distinguishes an Error reason (used verbatim) from any other
    /// reason (stringified into a wrapper). Rust carries that distinction.
    pub is_error: bool,
}

#[derive(Clone)]
pub struct AbortSignal {
    receiver: watch::Receiver<Option<AbortReason>>,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.receiver.borrow().is_some()
    }

    pub fn reason(&self) -> Option<AbortReason> {
        self.receiver.borrow().clone()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.receiver.clone();
        if receiver.borrow().is_some() {
            return;
        }
        let _ = receiver.wait_for(Option::is_some).await;
    }

    /// The wire-level cancellation error: Error reasons are verbatim, all
    /// other reasons use the app-server wrapper exactly as the TypeScript does.
    pub fn app_server_abort_message(&self) -> String {
        match self.reason() {
            Some(reason) if reason.is_error => reason.message,
            Some(reason) => format!(
                "subagent-codex: app-server request aborted: {}",
                reason.message
            ),
            None => "subagent-codex: app-server request aborted: undefined".into(),
        }
    }

    /// The JSON-RPC transport's separate abandonment vocabulary.
    pub fn json_rpc_abort_message(&self) -> String {
        match self.reason() {
            Some(reason) if reason.is_error => reason.message,
            Some(reason) => format!("JSON-RPC request aborted: {}", reason.message),
            None => "JSON-RPC request aborted: undefined".into(),
        }
    }
}

#[derive(Clone)]
pub struct AbortController {
    sender: Arc<watch::Sender<Option<AbortReason>>>,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(None);
        Self {
            sender: Arc::new(sender),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            receiver: self.sender.subscribe(),
        }
    }

    pub fn abort(&self) {
        self.abort_with("undefined", false);
    }

    pub fn abort_with(&self, message: impl Into<String>, is_error: bool) {
        let _ = self.sender.send_if_modified(|reason| {
            if reason.is_some() {
                return false;
            }
            *reason = Some(AbortReason {
                message: message.into(),
                is_error,
            });
            true
        });
    }

    pub fn abort_error(&self, message: impl Into<String>) {
        self.abort_with(message, true);
    }
}

/// Maximum UTF-8 size of a provider-authored diagnostic.
pub const MAX_SUBAGENT_DIAGNOSTIC_BYTES: usize = 4_096;
pub const DIAGNOSTIC_TRUNCATION_SUFFIX: &str = "\n[diagnostic truncated]";

/// Limit diagnostic text without splitting a UTF-8 sequence, matching the
/// shared out-of-process subagent settlement helper byte-for-byte.
pub fn limit_subagent_diagnostic(diagnostic: &str) -> String {
    let bytes = diagnostic.as_bytes();
    if bytes.len() <= MAX_SUBAGENT_DIAGNOSTIC_BYTES {
        return diagnostic.into();
    }
    let suffix_len = DIAGNOSTIC_TRUNCATION_SUFFIX.len();
    let mut prefix_len = MAX_SUBAGENT_DIAGNOSTIC_BYTES - suffix_len;
    while prefix_len > 0 && (bytes[prefix_len] & 0b1100_0000) == 0b1000_0000 {
        prefix_len -= 1;
    }
    format!(
        "{}{}",
        String::from_utf8_lossy(&bytes[..prefix_len]),
        DIAGNOSTIC_TRUNCATION_SUFFIX
    )
}

/// Normalize a provider result diagnostic at the seam boundary.
pub fn normalize_subagent_diagnostic(mut result: SubagentResult) -> SubagentResult {
    if let Some(diagnostic) = result.diagnostic.as_deref() {
        result.diagnostic = Some(limit_subagent_diagnostic(diagnostic));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_limit_preserves_utf8_and_marks_truncation() {
        let mut text = "a".repeat(4_096 - DIAGNOSTIC_TRUNCATION_SUFFIX.len() - 1);
        text.push('é');
        text.push_str(&"b".repeat(100));
        let limited = limit_subagent_diagnostic(&text);
        assert!(limited.len() <= MAX_SUBAGENT_DIAGNOSTIC_BYTES);
        assert!(limited.ends_with(DIAGNOSTIC_TRUNCATION_SUFFIX));
        assert!(!limited.contains('é'));
    }

    #[tokio::test]
    async fn cancellation_is_first_winner_and_reasoned() {
        let controller = AbortController::new();
        let signal = controller.signal();
        assert!(!signal.aborted());
        controller.abort_error("subagent-codex: run cancelled locally");
        controller.abort_with("later", false);
        signal.cancelled().await;
        assert_eq!(
            signal.app_server_abort_message(),
            "subagent-codex: run cancelled locally"
        );
    }
}
