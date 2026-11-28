//! Stable subagent failure taxonomy.
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentErrorCode {
    InvalidName,
    DuplicateName,
    InvalidGoal,
    DepthLimit,
    NotFound,
    AlreadyTerminal,
    Busy,
    Cancelled,
    LaunchFailed,
    StructuredOutputInvalid,
    ArchiveRejected,
    Protocol,
}

#[derive(Debug, Error)]
#[error("{message}")]
pub struct SubagentError {
    pub code: SubagentErrorCode,
    pub message: String,
}
impl SubagentError {
    pub fn new(code: SubagentErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
pub type SubagentResult<T> = Result<T, SubagentError>;
