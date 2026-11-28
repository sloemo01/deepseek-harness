//! Settled native gestures shared by directory, path, and delivery controls.

/// Failure kind of one settled gesture, keyed to the `path.*` copy it announces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenInAppPathFailure {
    OpenError,
    RevealError,
}

impl OpenInAppPathFailure {
    /// `PresentedOpenFailure` wire/log spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenError => "openError",
            Self::RevealError => "revealError",
        }
    }
}

/// Acknowledged open or reveal, named failure, or deliberately skipped gesture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenInAppOutcome {
    Opened,
    Revealed,
    Failed(OpenInAppPathFailure),
    Skipped,
}

impl OpenInAppOutcome {
    /// `PresentedOpenOutcome.kind` wire/log spelling.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Opened => "opened",
            Self::Revealed => "revealed",
            Self::Failed(_) => "failed",
            Self::Skipped => "skipped",
        }
    }
}
