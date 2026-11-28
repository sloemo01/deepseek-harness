//! Error vocabulary of the Session listing tools.
//!
//! `ToolArgsError` is model/tool-runtime visible and therefore mirrors the
//! TypeScript oracle's name, code, message, and violation ordering exactly.

use std::fmt;

use dsh_prelude::anyhow;

/// Invalid model-generated arguments for a typed tool.
///
/// Mirrors `ToolArgsError` from `packages/core/tools/src/schema.ts`: the
/// display message is `invalid arguments: ` followed by the violations joined
/// with `; `, the stable error name is `ToolArgsError`, and the code is
/// `INVALID_ARGS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError {
    violations: Vec<String>,
}

impl ToolArgsError {
    /// Build one typed argument failure in schema-walk or operation order.
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }

    /// Individual violations in the oracle's emission order.
    pub fn violations(&self) -> &[String] {
        &self.violations
    }

    /// Stable JavaScript error name.
    pub fn error_name(&self) -> &'static str {
        "ToolArgsError"
    }

    /// Stable Harness failure code.
    pub fn code(&self) -> &'static str {
        "INVALID_ARGS"
    }
}

impl fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid arguments: {}", self.violations.join("; "))
    }
}

impl std::error::Error for ToolArgsError {}

/// Cooperative cancellation as surfaced by a tool execution.
///
/// Rust's `CancellationToken` does not carry JavaScript's arbitrary abort
/// reason. Integrators that can preserve a reason should do so in the tool
/// executor; this value is the standard `AbortError` shape used when only the
/// cancellation bit is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AbortError;

impl AbortError {
    /// Stable JavaScript error name.
    pub fn error_name(&self) -> &'static str {
        "AbortError"
    }

    /// Stable Harness failure code.
    pub fn code(&self) -> &'static str {
        "ABORTED"
    }
}

impl fmt::Display for AbortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("This operation was aborted")
    }
}

impl std::error::Error for AbortError {}

/// A numeric millisecond timestamp outside the ECMAScript Date range.
///
/// The oracle calls `new Date(value).toISOString()`, which throws a
/// `RangeError` whose message is exactly `Invalid time value`. This type keeps
/// that externally visible behavior instead of silently clamping the result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InvalidTimestampError {
    millis: f64,
}

impl InvalidTimestampError {
    pub(crate) fn new(millis: f64) -> Self {
        Self { millis }
    }

    /// The rejected Unix epoch millisecond value.
    pub fn millis(&self) -> f64 {
        self.millis
    }

    /// Stable JavaScript error name for the oracle failure.
    pub fn error_name(&self) -> &'static str {
        "RangeError"
    }
}

impl fmt::Display for InvalidTimestampError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Invalid time value")
    }
}

impl std::error::Error for InvalidTimestampError {}

/// Failure of one listing operation.
///
/// Invalid input and cancellation are typed exactly as in TypeScript. Query,
/// cache, and registry implementation failures intentionally propagate as
/// their original `anyhow` payload instead of being reclassified; the oracle
/// likewise rejects with the original service failure.
#[derive(Debug)]
pub enum SessionListError {
    /// Model arguments failed either JSON-Schema validation or the tool's own
    /// pagination/workspace checks.
    InvalidArguments(ToolArgsError),
    /// The caller cancellation signal was observed at one of the oracle's
    /// explicit cancellation points.
    Aborted(AbortError),
    /// Corpus enumeration failed.
    Query(anyhow::Error),
    /// Workspace registry order, membership, or archive-state access failed.
    Registry(anyhow::Error),
    /// Projection-cache or live-projection metadata access failed.
    Metadata(anyhow::Error),
    /// A durable millisecond timestamp cannot be represented as a JavaScript
    /// Date and therefore cannot produce the oracle's ISO wire value.
    InvalidTimestamp(InvalidTimestampError),
}

impl SessionListError {
    /// Stable Harness/JavaScript code when the oracle defines one.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::InvalidArguments(error) => Some(error.code()),
            Self::Aborted(error) => Some(error.code()),
            Self::Query(_) | Self::Registry(_) | Self::Metadata(_) | Self::InvalidTimestamp(_) => {
                None
            }
        }
    }

    /// Stable error name when the oracle defines one.
    pub fn error_name(&self) -> Option<&'static str> {
        match self {
            Self::InvalidArguments(error) => Some(error.error_name()),
            Self::Aborted(error) => Some(error.error_name()),
            Self::InvalidTimestamp(error) => Some(error.error_name()),
            Self::Query(_) | Self::Registry(_) | Self::Metadata(_) => None,
        }
    }
}

impl fmt::Display for SessionListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArguments(error) => fmt::Display::fmt(error, f),
            Self::Aborted(error) => fmt::Display::fmt(error, f),
            Self::Query(error) | Self::Registry(error) | Self::Metadata(error) => {
                fmt::Display::fmt(error, f)
            }
            Self::InvalidTimestamp(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for SessionListError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidArguments(error) => Some(error),
            Self::Aborted(error) => Some(error),
            Self::Query(error) | Self::Registry(error) | Self::Metadata(error) => {
                Some(error.as_ref())
            }
            Self::InvalidTimestamp(error) => Some(error),
        }
    }
}

impl From<ToolArgsError> for SessionListError {
    fn from(error: ToolArgsError) -> Self {
        Self::InvalidArguments(error)
    }
}

impl From<AbortError> for SessionListError {
    fn from(error: AbortError) -> Self {
        Self::Aborted(error)
    }
}

impl From<InvalidTimestampError> for SessionListError {
    fn from(error: InvalidTimestampError) -> Self {
        Self::InvalidTimestamp(error)
    }
}
