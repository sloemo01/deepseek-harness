//! Stable Remote-domain errors used by the Session Controller.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Caller-visible Remote failure with a stable machine-readable code and
/// JSON detail object. The wire representation intentionally matches the
/// TypeScript Typert contract: `code`, `message`, and `details`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct RemoteError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: Value,
}

impl RemoteError {
    /// Construct one failure. `details` must be an object; non-object input is
    /// wrapped under `value` rather than silently dropping diagnostic data.
    pub fn new(code: impl Into<String>, message: impl Into<String>, details: Value) -> Self {
        let details = if details.is_object() {
            details
        } else {
            json!({ "value": details })
        };
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new("gateway/bad-request", message, json!({}))
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("gateway/internal", message, json!({}))
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new("gateway/cancelled", message, json!({}))
    }

    pub fn session_not_found(session_id: &str) -> Self {
        Self::new(
            "session/not-found",
            format!("session \"{session_id}\" not found"),
            json!({ "sessionId": session_id }),
        )
    }

    /// Attach one detail key while preserving the existing detail object.
    pub fn with_detail(mut self, key: &str, value: Value) -> Self {
        if !self.details.is_object() {
            self.details = json!({});
        }
        if let Some(object) = self.details.as_object_mut() {
            object.insert(key.to_owned(), value);
        }
        self
    }

    /// Whether this failure carries the supplied stable Remote code.
    pub fn has_code(&self, code: &str) -> bool {
        self.code == code
    }
}

impl Display for RemoteError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl Error for RemoteError {}

/// Convenient result alias for controller operations.
pub type RemoteResult<T> = Result<T, RemoteError>;

/// Extract a Remote-shaped error code from an arbitrary error display chain.
/// Integration facades use typed errors where possible; this helper exists for
/// adapters that still report legacy coded failures as strings.
pub fn remote_code_from_message(message: &str) -> Option<&str> {
    let (code, rest) = message.split_once(':')?;
    if code.contains('/') && !rest.is_empty() {
        Some(code)
    } else {
        None
    }
}
