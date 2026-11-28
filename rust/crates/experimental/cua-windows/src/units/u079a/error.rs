//! Native error type mirroring `NativeError` from `@deepseek-ai/dsh-cua/native-client`.
//!
//! The shared crate lane owns the canonical type; this narrow local copy preserves the
//! exact message shape (`{code}: {message}`) and cause chaining the Windows provider
//! relies on, until the shared port exposes it.

use std::error::Error;
use std::fmt;

/// Native refusal, transport failure, or host-side CUA refusal with a stable machine-readable code.
#[derive(Debug)]
pub struct NativeError {
    pub code: String,
    /// Actionable diagnostic with the `{code}: ` prefix, matching the TypeScript message shape.
    pub message: String,
    /// Original failure message chain when available.
    pub cause: Option<Box<dyn Error + Send + Sync>>,
}

impl NativeError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        let code = code.into();
        let message = message.into();
        Self {
            message: format!("{code}: {message}"),
            code,
            cause: None,
        }
    }

    pub fn with_cause(
        code: impl Into<String>,
        message: impl Into<String>,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        let mut error = Self::new(code, message);
        error.cause = Some(Box::new(cause));
        error
    }

    /// Append the Windows CUA exception log tail to this error's message.
    ///
    /// Mirrors `withWindowsLog`: the appended text is
    /// `\nWindows CUA exception log ({logPath}):\n{diagnostics}`.
    pub fn attach_windows_log(&mut self, log_path: &str, diagnostics: &str) {
        self.message.push_str(&format!(
            "\nWindows CUA exception log ({log_path}):\n{diagnostics}"
        ));
    }
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for NativeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

/// Plain error adapter for failures that are not `NativeError`s, mirroring `failure()`.
#[derive(Debug)]
pub struct PlainError(pub String);

impl fmt::Display for PlainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for PlainError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_carries_code_prefix() {
        let error = NativeError::new(
            "WSL_INTEROP",
            "wslpath did not return an absolute cache directory",
        );
        assert_eq!(
            error.message,
            "WSL_INTEROP: wslpath did not return an absolute cache directory"
        );
        assert_eq!(error.code, "WSL_INTEROP");
    }
}
