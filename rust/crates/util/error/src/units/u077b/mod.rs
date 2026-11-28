//! Rust port of `packages/util/error` (unit `u077b`).
//!
//! Harness error base with a stable machine-routable code and chained cause.
//! Package errors extend it so tool results and replay can retain failure class.
//!
//! In TypeScript, `HarnessError` extends `Error` and carries a `code` (stable,
//! programmatic — e.g. `NO_ADAPTER`, `INVALID_ARGS`) distinct from the
//! human-readable `message`, plus `cause` chaining. Rust has no exception
//! hierarchy, so the port is a struct implementing [`std::error::Error`] with
//! an optional boxed `source` chain playing the role of `cause`.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

/// Base type for all harness errors. Carries a `code` (stable, programmatic —
/// e.g. `RATE_LIMIT`); route on this, never by parsing `message`. `name`
/// mirrors the subclass constructor name of the TypeScript original; callers
/// constructing one directly should pass their own error type name.
#[derive(Debug)]
pub struct HarnessError {
    /// Stable machine-routable failure class (e.g. `RATE_LIMIT`).
    pub code: String,
    /// Error type name, defaulting to `HarnessError` like the base class.
    pub name: String,
    message: String,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl HarnessError {
    /// Construct a harness error with the base `HarnessError` name and no cause.
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            name: "HarnessError".to_string(),
            message: message.into(),
            cause: None,
        }
    }

    /// Construct with an explicit subclass name, mirroring `new.target.name`.
    pub fn named(
        name: impl Into<String>,
        message: impl Into<String>,
        code: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            name: name.into(),
            message: message.into(),
            cause: None,
        }
    }

    /// Attach a chained cause, matching `ErrorOptions.cause` chaining.
    pub fn with_cause(mut self, cause: impl Error + Send + Sync + 'static) -> Self {
        self.cause = Some(Box::new(cause));
        self
    }

    /// Human-readable message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for HarnessError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for HarnessError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_code_and_message() {
        let err = HarnessError::new("rate limited", "RATE_LIMIT");
        assert_eq!(err.code, "RATE_LIMIT");
        assert_eq!(err.message(), "rate limited");
        assert_eq!(err.name, "HarnessError");
        assert_eq!(format!("{err}"), "rate limited");
    }

    #[test]
    fn supports_subclass_name() {
        let err = HarnessError::named("NoAdapterError", "missing", "NO_ADAPTER");
        assert_eq!(err.name, "NoAdapterError");
        assert_eq!(err.code, "NO_ADAPTER");
    }

    #[test]
    fn chains_cause_as_source() {
        let inner = HarnessError::new("disk full", "IO_ERROR");
        let outer = HarnessError::new("write failed", "WRITE_FAILED").with_cause(inner);
        let source = outer.source().expect("cause is exposed as source");
        assert_eq!(format!("{source}"), "disk full");
    }
}
