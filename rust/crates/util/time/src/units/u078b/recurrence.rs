//! Bounded recurrence result and validation vocabulary.

use serde::{Deserialize, Serialize};

use crate::units::u078b::instant::{
    InstantResult, four_digit_year_epoch, is_four_digit_year_instant,
};

/// Latest admitted occurrence and the first future occurrence, if one exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurrenceOccurrence {
    pub occurrence_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_scheduled_at: Option<String>,
}

/// Why recurrence content cannot be evaluated by the bounded engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceRejection {
    Syntax,
    TimeZone,
    Density,
}

/// Internal validation failure, contained by public parsers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurrenceInputError {
    pub reason: RecurrenceRejection,
    pub message: String,
    pub cause: Option<String>,
}

impl RecurrenceInputError {
    pub fn syntax(message: impl Into<String>) -> Self {
        Self {
            reason: RecurrenceRejection::Syntax,
            message: message.into(),
            cause: None,
        }
    }

    pub fn new(reason: RecurrenceRejection, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            cause: None,
        }
    }

    pub fn with_cause(mut self, cause: impl Into<String>) -> Self {
        self.cause = Some(cause.into());
        self
    }
}

impl std::fmt::Display for RecurrenceInputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RecurrenceInputError {}

/// A parsed recurrence or its validation refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecurrenceResult<T> {
    Accepted {
        rule: T,
    },
    Rejected {
        reason: RecurrenceRejection,
        detail: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cause: Option<String>,
    },
}

impl<T> RecurrenceResult<T> {
    pub fn parse(result: Result<T, RecurrenceInputError>) -> Self {
        match result {
            Ok(rule) => Self::Accepted { rule },
            Err(error) => Self::Rejected {
                reason: error.reason,
                detail: error.message,
                cause: error.cause,
            },
        }
    }

    pub fn accepted(&self) -> bool {
        matches!(self, Self::Accepted { .. })
    }
}

/// Validate the explicit decision and its committed lower bound.
pub fn recurrence_decision(scheduled_at: &str, accepted_at: f64) -> Result<i64, String> {
    let saved_target = four_digit_year_epoch(scheduled_at);
    let saved = match saved_target {
        InstantResult::Accepted { epoch } => Some(epoch),
        InstantResult::Rejected { .. } => None,
    };
    if !is_four_digit_year_instant(accepted_at)
        || saved.is_none()
        || (accepted_at as i64) < saved.unwrap_or(i64::MAX)
    {
        return Err(
            "Recurrence decision must be representable and at or after its committed target".into(),
        );
    }
    Ok(saved.expect("validated saved target"))
}
