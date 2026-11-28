//! Semantic colors for each displayed task status.

use crate::units::u053b::TaskStatus;

/// Tag tones used by the shared native tag presenter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Neutral,
    Info,
    Warning,
    Success,
    Quiet,
}

impl StatusTone {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Success => "success",
            Self::Quiet => "quiet",
        }
    }
}

/// Exact `statusTones` mapping from the TypeScript client.
pub fn status_tone(status: TaskStatus) -> StatusTone {
    match status {
        TaskStatus::Pending | TaskStatus::Paused => StatusTone::Neutral,
        TaskStatus::Active => StatusTone::Info,
        TaskStatus::Blocked => StatusTone::Warning,
        TaskStatus::Done => StatusTone::Success,
        TaskStatus::Retired => StatusTone::Quiet,
    }
}
