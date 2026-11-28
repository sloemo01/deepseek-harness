//! Bounded calendar recurrence vocabulary shared by Cron and RRULE, ported
//! from `dsh-util-time`'s `recurrence.ts`.

use crate::units::u024a::instant::{
    InstantResult, four_digit_year_epoch, is_four_digit_year_instant,
};

/// Latest admitted occurrence and the first future occurrence, if one exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurrenceOccurrence {
    /// Latest due UTC occurrence, never before the committed lower bound.
    pub occurrence_at: String,
    /// First strictly future UTC occurrence, absent at exhaustion.
    pub next_scheduled_at: Option<String>,
}

/// Why recurrence content cannot be evaluated by the bounded engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecurrenceRejection {
    Syntax,
    TimeZone,
    Density,
}

impl RecurrenceRejection {
    pub fn as_str(self) -> &'static str {
        match self {
            RecurrenceRejection::Syntax => "syntax",
            RecurrenceRejection::TimeZone => "time_zone",
            RecurrenceRejection::Density => "density",
        }
    }
}

/// Internal validation failure, contained by the public parsers.
#[derive(Debug, Clone)]
pub struct RecurrenceInputError {
    pub reason: &'static str,
    pub message: String,
}

impl RecurrenceInputError {
    pub fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for RecurrenceInputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RecurrenceInputError {}

/// A parsed recurrence or its validation reason; no consumer-specific error codes.
#[derive(Debug)]
pub enum RecurrenceResult<T> {
    Accepted {
        rule: T,
    },
    Rejected {
        reason: &'static str,
        detail: String,
    },
}

/// Contain recurrence validation failures while preserving unexpected implementation errors.
pub fn parse_recurrence<T>(
    parse: impl FnOnce() -> Result<T, RecurrenceInputError>,
) -> RecurrenceResult<T> {
    match parse() {
        Ok(rule) => RecurrenceResult::Accepted { rule },
        Err(error) => RecurrenceResult::Rejected {
            reason: error.reason,
            detail: error.message,
        },
    }
}

/// Validate the explicit decision and its committed lower bound before calendar arithmetic.
///
/// Returns the committed epoch, or an error message mirroring the TypeScript
/// `RangeError` for an invalid decision.
pub fn recurrence_decision(scheduled_at: &str, accepted_at: i64) -> Result<i64, String> {
    let saved_target = four_digit_year_epoch(scheduled_at);
    let saved_epoch = match saved_target {
        InstantResult::Accepted { epoch } => Some(epoch),
        InstantResult::Rejected { .. } => None,
    };
    if !is_four_digit_year_instant(accepted_at)
        || saved_epoch.is_none()
        || accepted_at < saved_epoch.unwrap_or(0)
    {
        return Err(
            "Recurrence decision must be representable and at or after its committed target"
                .to_owned(),
        );
    }
    Ok(saved_epoch.unwrap_or(0))
}
