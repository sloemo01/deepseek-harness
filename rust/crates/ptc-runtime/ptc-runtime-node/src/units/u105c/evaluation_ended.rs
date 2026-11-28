//! Import cancellation belongs to an evaluation, not to a module's cached failure.

use std::fmt;

/// Error thrown when an evaluation ends while an import decision or load is in
/// flight. `retains_state` decides whether the process can be reused by a later
/// evaluation after this cancellation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEvaluationEndedError {
    pub retains_state: bool,
    pub pending: bool,
}

impl ImportEvaluationEndedError {
    pub fn new(retains_state: bool) -> Self {
        Self {
            retains_state,
            pending: false,
        }
    }

    pub fn pending(retains_state: bool) -> Self {
        Self {
            retains_state,
            pending: true,
        }
    }

    pub fn message(&self) -> &'static str {
        if self.pending {
            "PTC evaluation ended before its import completed"
        } else {
            "PTC evaluation has ended; import modules from a new run_code evaluation"
        }
    }
}

impl fmt::Display for ImportEvaluationEndedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ImportEvaluationEndedError {}

impl ImportEvaluationEndedError {
    /// Convert this typed cancellation into the import-handler failure carrier
    /// used by the evaluator bridge. `evaluation_ended` stores `retains_state`.
    pub fn to_import_failure(&self) -> crate::units::u105b::types::ProgramImportFailure {
        crate::units::u105b::types::ProgramImportFailure::evaluation_ended(
            self.message(),
            self.retains_state,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_messages_match_the_wire_diagnostics() {
        assert_eq!(
            ImportEvaluationEndedError::new(true).to_string(),
            "PTC evaluation has ended; import modules from a new run_code evaluation"
        );
        assert_eq!(
            ImportEvaluationEndedError::pending(false).to_string(),
            "PTC evaluation ended before its import completed"
        );
    }
}
