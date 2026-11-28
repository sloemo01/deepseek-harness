//! Classified failures shared by conversion and its consumers.

use std::borrow::Cow;
use std::error::Error;
use std::fmt::{Display, Formatter};

use dsh_prelude::serde::{Deserialize, Serialize};

/// Failure categories a conversion consumer can present without exposing engine diagnostics.
///
/// The string representation is part of the `document-render/failed` wire contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum OfficeKitErrorCode {
    InputTooLarge,
    OutputTooLarge,
    InvalidDocument,
    UnsupportedFormat,
    InvalidOutput,
    Timeout,
    Unavailable,
    Failed,
    Busy,
    SourceChanged,
    InvalidRequest,
}

impl OfficeKitErrorCode {
    /// Exact lowercase wire/localization spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InputTooLarge => "input-too-large",
            Self::OutputTooLarge => "output-too-large",
            Self::InvalidDocument => "invalid-document",
            Self::UnsupportedFormat => "unsupported-format",
            Self::InvalidOutput => "invalid-output",
            Self::Timeout => "timeout",
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
            Self::Busy => "busy",
            Self::SourceChanged => "source-changed",
            Self::InvalidRequest => "invalid-request",
        }
    }
}

impl Display for OfficeKitErrorCode {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classified conversion failure; engine details remain in the contained cause text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OfficeKitError {
    code: OfficeKitErrorCode,
    message: Cow<'static, str>,
    cause: Option<String>,
}

impl OfficeKitError {
    /// Create a classified conversion failure.
    pub fn new(code: OfficeKitErrorCode, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            code,
            message: message.into(),
            cause: None,
        }
    }

    /// Create a classified failure while retaining the underlying diagnostic as text.
    pub fn with_cause(
        code: OfficeKitErrorCode,
        message: impl Into<Cow<'static, str>>,
        cause: impl Display,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            cause: Some(cause.to_string()),
        }
    }

    /// Consumer-safe category.
    pub const fn code(&self) -> OfficeKitErrorCode {
        self.code
    }

    /// Diagnostic explaining the failed conversion.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Underlying engine or filesystem diagnostic, when one was supplied.
    pub fn cause_text(&self) -> Option<&str> {
        self.cause.as_deref()
    }
}

impl Display for OfficeKitError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for OfficeKitError {}

impl From<std::io::Error> for OfficeKitError {
    fn from(error: std::io::Error) -> Self {
        Self::with_cause(
            OfficeKitErrorCode::InvalidOutput,
            "The converter output could not be read.",
            error,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{OfficeKitError, OfficeKitErrorCode};

    #[test]
    fn error_codes_keep_wire_spelling() {
        assert_eq!(
            OfficeKitErrorCode::InputTooLarge.to_string(),
            "input-too-large"
        );
        assert_eq!(
            OfficeKitErrorCode::InvalidRequest.to_string(),
            "invalid-request"
        );
        let error = OfficeKitError::new(OfficeKitErrorCode::Busy, "busy");
        assert_eq!(error.code(), OfficeKitErrorCode::Busy);
        assert_eq!(error.to_string(), "busy");
    }
}
