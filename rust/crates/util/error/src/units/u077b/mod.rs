//! Harness error base with a stable machine-routable code and chained cause.

use std::error::Error;
use std::fmt;

/// Base error for harness failures. `code` is the stable programmatic failure
/// class; consumers must route on it rather than parsing `message`.
#[derive(Debug)]
pub struct HarnessError {
    message: String,
    /// Stable machine-routable failure class, for example `RATE_LIMIT`.
    pub code: String,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl HarnessError {
    /// Construct an error without a chained cause.
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
            cause: None,
        }
    }

    /// Construct an error with the standard chained cause.
    pub fn with_cause(
        message: impl Into<String>,
        code: impl Into<String>,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
            cause: Some(Box::new(cause)),
        }
    }

    /// Human-readable message passed at construction.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for HarnessError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|error| error as &(dyn Error + 'static))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn exposes_code_message_and_cause() {
        let error = HarnessError::with_cause(
            "outer",
            "OUTER",
            io::Error::new(io::ErrorKind::Other, "inner"),
        );
        assert_eq!(error.code, "OUTER");
        assert_eq!(error.to_string(), "outer");
        assert_eq!(
            error.source().map(ToString::to_string).as_deref(),
            Some("inner")
        );
    }
}
