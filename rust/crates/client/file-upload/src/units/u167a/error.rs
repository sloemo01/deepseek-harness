//! Error and cancellation primitives shared by the client and host upload paths.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use crate::units::u167a::types::ErrorDetails;

/// Exact serializable Remote failure facts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: ErrorDetails,
}

impl RemoteError {
    pub fn new(code: impl Into<String>, message: impl Into<String>, details: ErrorDetails) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    pub fn attachment_invalid(message: impl Into<String>, reason: &str) -> Self {
        Self::new(
            "session/attachment-invalid",
            message,
            detail_object(json!({ "reason": reason })),
        )
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("gateway/internal", message, Map::new())
    }

    pub fn cancelled() -> Self {
        Self::new(
            "gateway/cancelled",
            "The operation was aborted.",
            Map::new(),
        )
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteError {}

/// Rust-native form of the TypeScript `RemoteResult<T>` union.
pub type RemoteResult<T> = Result<T, RemoteError>;

pub fn detail_object(value: Value) -> ErrorDetails {
    match value {
        Value::Object(object) => object,
        _ => Map::new(),
    }
}

/// Storage failure classification supplied by the attachment owner.  This is a
/// narrow cross-lane facade: the future attachment crate owns the concrete
/// error type, while this unit only needs to distinguish Remote passthrough,
/// coded attachment failures, and uncategorized internal failures.  Internal
/// messages must already use the oracle's `String(error)` spelling; adapters
/// should not substitute a Rust-only error chain format.
#[derive(Clone, Debug, PartialEq)]
pub enum StoreFailure {
    Remote(RemoteError),
    Attachment { code: String, message: String },
    Internal(String),
}

impl StoreFailure {
    pub fn internal(error: impl fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }

    pub fn attachment(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Attachment {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn abort() -> Self {
        Self::Internal("AbortError: The operation was aborted.".to_owned())
    }
}

impl fmt::Display for StoreFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remote(error) => error.fmt(f),
            Self::Attachment { code, message } => write!(f, "{code}: {message}"),
            Self::Internal(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for StoreFailure {}

/// Failure of one byte-stream producer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByteStreamError(pub String);

impl ByteStreamError {
    pub fn new(error: impl fmt::Display) -> Self {
        Self(error.to_string())
    }
}

impl fmt::Display for ByteStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ByteStreamError {}

/// Cooperative cancellation equivalent to the upload-facing part of `AbortSignal`.
///
/// Clones share one cancellation state.  `throw_if_aborted` deliberately
/// reports the JavaScript DOMException spelling because the oracle wraps that
/// text into its externally visible storage error message.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            self.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            if self.is_cancelled() {
                return;
            }
            // Register the waiter before re-checking the atomic flag.  `notify_waiters`
            // has no retained permit, so checking first without this ordering could
            // miss a cancellation that lands between the two operations.
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }

    pub fn throw_if_aborted(&self) -> Result<(), StoreFailure> {
        if self.is_cancelled() {
            Err(StoreFailure::abort())
        } else {
            Ok(())
        }
    }
}
