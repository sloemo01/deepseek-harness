//! Stable Schedule error types.
use super::types::ScheduleInputErrorCode;
use thiserror::Error;

#[derive(Debug, Error)]
#[error("{message}")]
pub struct ScheduleInputError {
    pub code: ScheduleInputErrorCode,
    pub message: String,
}
impl ScheduleInputError {
    pub fn new(code: ScheduleInputErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
#[derive(Debug, Error)]
#[error("corrupt_schedule_log: {0}")]
pub struct ScheduleLogError(pub String);
pub type InputResult<T> = Result<T, ScheduleInputError>;
pub type LogResult<T> = Result<T, ScheduleLogError>;
