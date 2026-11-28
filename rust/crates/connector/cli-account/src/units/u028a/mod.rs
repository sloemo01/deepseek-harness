//! Shared CLI-account connector runtime primitives.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliCommandFailure {
    pub command: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}
impl std::fmt::Display for CliCommandFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} failed", self.command)
    }
}
impl std::error::Error for CliCommandFailure {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliCommandResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CliOperationControl {
    pub timeout: Duration,
    pub env: BTreeMap<String, String>,
}

/// Interpolate `{name}` placeholders. Unknown placeholders remain verbatim, exactly
/// matching the Plugins-page localized text contract.
pub fn interpolate(template: &str, params: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        out.push_str(params.get(name).map(String::as_str).unwrap_or_else(|| {
            // Caller-visible fallback includes the braces, so reconstruction below is intentional.
            ""
        }));
        if !params.contains_key(name) {
            out.push('{');
            out.push_str(name);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Build one localized text object from dictionaries in every language they hold,
/// always including the English fallback result.
pub fn account_text(
    dictionaries: &BTreeMap<String, BTreeMap<String, String>>,
    key: &str,
    params: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    for (language, dictionary) in dictionaries {
        if let Some(template) = dictionary.get(key) {
            result.insert(language.clone(), interpolate(template, params));
        }
    }
    if let Some(en) = dictionaries.get("en").and_then(|d| d.get(key)) {
        result.insert("en".into(), interpolate(en, params));
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliAccountView {
    pub kind: String,
    pub phase: String,
    pub account: Option<Value>,
    pub detail: Option<String>,
}

/// Shell command output is trusted only on status zero; stderr is retained for
/// typed diagnostics while never being shown as account identity.
pub fn require_success(
    command: &str,
    result: CliCommandResult,
) -> Result<String, CliCommandFailure> {
    if result.exit_code == 0 {
        return Ok(result.stdout);
    }
    Err(CliCommandFailure {
        command: command.into(),
        stderr: result.stderr,
        exit_code: Some(result.exit_code),
    })
}

/// Parse a CLI's JSON stdout strictly: empty or malformed output is a command
/// failure rather than signed-out state.
pub fn parse_json_stdout(command: &str, stdout: &str) -> Result<Value, CliCommandFailure> {
    serde_json::from_str(stdout.trim()).map_err(|error| CliCommandFailure {
        command: command.into(),
        stderr: format!("invalid JSON output: {error}"),
        exit_code: None,
    })
}

/// One serialized CLI operation queue. Concurrent sign-in/account mutations are
/// externally ambiguous, so callers enqueue them and observe completion in order.
#[derive(Default)]
pub struct CliOperationQueue {
    depth: std::sync::atomic::AtomicUsize,
}
impl CliOperationQueue {
    pub fn enter(&self) -> CliOperationLease<'_> {
        self.depth.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        CliOperationLease { queue: self }
    }
    pub fn is_busy(&self) -> bool {
        self.depth.load(std::sync::atomic::Ordering::SeqCst) != 0
    }
}
pub struct CliOperationLease<'a> {
    queue: &'a CliOperationQueue,
}
impl Drop for CliOperationLease<'_> {
    fn drop(&mut self) {
        self.queue
            .depth
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolation_preserves_unknown_placeholders() {
        let mut p = BTreeMap::new();
        p.insert("name".to_string(), "Ada".to_string());
        assert_eq!(
            interpolate("Hello {name}, {missing}", &p),
            "Hello Ada, {missing}"
        );
    }
    #[test]
    fn nonzero_exit_is_failure() {
        let failure = require_success(
            "whoami",
            CliCommandResult {
                stdout: String::new(),
                stderr: "no".into(),
                exit_code: 2,
            },
        )
        .unwrap_err();
        assert_eq!(failure.exit_code, Some(2));
    }
}
