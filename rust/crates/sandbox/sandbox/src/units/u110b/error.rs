//! Lane-local harness-error base used until the shared Rust error unit is integrated.

use std::error::Error;
use std::fmt;

/**
 * Base type for harness errors: a stable machine-routable `code`, the
 * TypeScript subclass-style `name`, a human message, and optional cause
 * chaining through Rust's `Error::source` mechanism.
 */
#[derive(Debug)]
pub struct HarnessError {
    /// Stable machine-routable failure class.
    pub code: String,
    /// Error type name, mirroring the TypeScript subclass constructor name.
    pub name: String,
    message: String,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl HarnessError {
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

    pub fn with_cause(mut self, cause: impl Error + Send + Sync + 'static) -> Self {
        self.cause = Some(Box::new(cause));
        self
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for HarnessError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}
