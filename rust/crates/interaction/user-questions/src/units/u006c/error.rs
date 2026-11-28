//! Stable user-question error taxonomy and provider-failure classification.
//!
//! JavaScript `Error` identity/prototype chains are process-local rather than
//! wire data. The native representation keeps the externally visible `name`,
//! `message`, `code`, and a serializable/debuggable cause projection.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use thiserror::Error;

/// Serializable facts about an error-like cause or transported rejection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ErrorFacts {
    /// JavaScript error/class name when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Stable coded-error discriminator when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Human-readable failure message.
    pub message: String,
    /// JSON projection of the original value when it was a plain transported object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

impl ErrorFacts {
    /// Facts for an ordinary error message.
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }

    /// Facts for a coded error.
    pub fn coded(
        name: impl Into<String>,
        message: impl Into<String>,
        code: impl Into<String>,
    ) -> Self {
        Self {
            name: Some(name.into()),
            code: Some(code.into()),
            message: message.into(),
            value: None,
        }
    }
}

impl fmt::Display for ErrorFacts {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

/// Stable error taxonomy for user-questions failures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserQuestionError {
    /// Human-readable exact diagnostic.
    pub message: String,
    /// Stable machine-readable code.
    pub code: String,
    /// Process-local cause projection when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Box<ErrorFacts>>,
}

impl UserQuestionError {
    /// Construct a coded user-question failure.
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
            cause: None,
        }
    }

    /// Construct a coded failure with a cause projection.
    pub fn with_cause(
        message: impl Into<String>,
        code: impl Into<String>,
        cause: ErrorFacts,
    ) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
            cause: Some(Box::new(cause)),
        }
    }

    /// TypeScript `error.name` compatibility.
    pub fn name(&self) -> &'static str {
        "UserQuestionError"
    }

    /// Serializable facts for this error.
    pub fn facts(&self) -> ErrorFacts {
        ErrorFacts {
            name: Some(self.name().to_owned()),
            code: Some(self.code.clone()),
            message: self.message.clone(),
            value: None,
        }
    }
}

impl fmt::Display for UserQuestionError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for UserQuestionError {}

/// Coded non-user-question harness failure, preserved rather than reclassified.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HarnessErrorData {
    /// Human-readable exact diagnostic.
    pub message: String,
    /// Stable machine-readable code.
    pub code: String,
    /// Optional error name; TypeScript's base class uses `HarnessError`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Process-local cause projection when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Box<ErrorFacts>>,
}

impl HarnessErrorData {
    /// Construct a coded harness failure.
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
            name: Some("HarnessError".to_owned()),
            cause: None,
        }
    }

    /// Serializable facts for this error.
    pub fn facts(&self) -> ErrorFacts {
        ErrorFacts {
            name: Some(
                self.name
                    .clone()
                    .unwrap_or_else(|| "HarnessError".to_owned()),
            ),
            code: Some(self.code.clone()),
            message: self.message.clone(),
            value: None,
        }
    }
}

impl fmt::Display for HarnessErrorData {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for HarnessErrorData {}

/// Error type returned by service operations. Rust makes the TypeScript
/// `UserQuestionError | HarnessError | unknown` throw union explicit.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum UserQuestionServiceError {
    /// Stable user-question taxonomy.
    #[error("{0}")]
    UserQuestion(#[from] UserQuestionError),
    /// A coded harness failure from the answerer, preserved unchanged.
    #[error("{0}")]
    Harness(#[from] HarnessErrorData),
    /// A non-coded failure propagated across an in-process boundary.
    #[error("{0}")]
    Other(ErrorFacts),
}

impl UserQuestionServiceError {
    /// Stable code when this failure carries one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::UserQuestion(error) => Some(&error.code),
            Self::Harness(error) => Some(&error.code),
            Self::Other(_) => None,
        }
    }

    /// Exact failure message.
    pub fn message(&self) -> &str {
        match self {
            Self::UserQuestion(error) => &error.message,
            Self::Harness(error) => &error.message,
            Self::Other(error) => &error.message,
        }
    }

    /// Project this failure to error facts for cancellation causes.
    pub fn facts(&self) -> ErrorFacts {
        match self {
            Self::UserQuestion(error) => error.facts(),
            Self::Harness(error) => error.facts(),
            Self::Other(error) => error.clone(),
        }
    }

    /// Restore a transported or process-local facts value using the TypeScript classification.
    pub fn from_facts(facts: ErrorFacts) -> Self {
        if facts.name.as_deref() == Some("UserQuestionError")
            && let Some(code) = facts.code.clone()
        {
            return Self::UserQuestion(UserQuestionError::with_cause(
                facts.message.clone(),
                code,
                facts,
            ));
        }
        if facts.code.is_some()
            && facts
                .name
                .as_deref()
                .is_some_and(|name| name.ends_with("Error"))
        {
            return Self::Harness(HarnessErrorData {
                message: facts.message.clone(),
                code: facts.code.clone().unwrap_or_default(),
                name: facts.name.clone(),
                cause: Some(Box::new(facts)),
            });
        }
        Self::Other(facts)
    }
}

/// `ask_user_question was aborted before the user answered`, with the original abort cause when known.
pub fn aborted_question(cause: Option<ErrorFacts>) -> UserQuestionError {
    let mut error = UserQuestionError::new(
        "ask_user_question was aborted before the user answered",
        "ASK_ABORTED",
    );
    error.cause = cause.map(Box::new);
    error
}

/// Failure representation accepted from an answerer implementation.
///
/// Cordis/Typert owners bridge their native error values into this enum. The
/// variants preserve every distinction that `ask()` and `askTimed()` use.
#[derive(Clone, Debug, PartialEq)]
pub enum ProviderFailure {
    /// A real user-question domain failure.
    UserQuestion(UserQuestionError),
    /// A wire-transported plain object with `name: "UserQuestionError"` and string message/code.
    TransportedUserQuestion {
        /// Transported message.
        message: String,
        /// Transported code.
        code: String,
        /// Projection of the transported value that becomes the restored error's cause.
        original: ErrorFacts,
    },
    /// A coded harness failure outside the user-question taxonomy.
    Harness(HarnessErrorData),
    /// An ordinary error-like failure with a message.
    Error(ErrorFacts),
    /// A non-error rejection value. JSON values retain their projection for diagnostics.
    Value(Value),
}

impl ProviderFailure {
    /// Restore a transported rejection object using the same shape test as the TypeScript service.
    pub fn transported(value: Value) -> Self {
        let is_user_question = value.as_object().is_some_and(|object| {
            object.get("name").and_then(Value::as_str) == Some("UserQuestionError")
                && object.get("message").and_then(Value::as_str).is_some()
                && object.get("code").and_then(Value::as_str).is_some()
        });
        if is_user_question {
            let object = value.as_object().expect("object shape checked above");
            let message = object
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let code = object
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            return Self::TransportedUserQuestion {
                message: message.clone(),
                code,
                original: ErrorFacts {
                    name: Some("UserQuestionError".to_owned()),
                    code: object
                        .get("code")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    message,
                    value: Some(value.clone()),
                },
            };
        }
        Self::Value(value)
    }

    /// Facts projection used as a cause.
    pub fn facts(&self) -> ErrorFacts {
        match self {
            Self::UserQuestion(error) => error.facts(),
            Self::TransportedUserQuestion { original, .. } => original.clone(),
            Self::Harness(error) => error.facts(),
            Self::Error(error) => error.clone(),
            Self::Value(value) => ErrorFacts {
                message: "the user-questions answerer failed before the user answered".to_owned(),
                value: Some(value.clone()),
                ..ErrorFacts::default()
            },
        }
    }
}
