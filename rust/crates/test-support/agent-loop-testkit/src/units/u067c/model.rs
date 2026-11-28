//! Unsupported Model placeholder for structural Agent stubs.
//!
//! Ported from `packages/test-support/agent-loop-testkit/src/model.ts`.

use dsh_core_agent::units::u031b::ModelSelection;

/// Error thrown by every operation of an unsupported Model placeholder.
pub const UNSUPPORTED_MODEL_ERROR: &str = "this test Agent does not support model selection";

/// Agent-owned access to the model choice for future steps, mirroring the
/// oracle `Model` interface.
pub trait Model {
    /// Resolve the choice for the next step to begin preparation, or `None`
    /// when no source names both provider and model.
    fn current(&self) -> Option<ModelSelection>;

    /// Replace the next step's complete selection.
    fn select(&self, selection: ModelSelection);
}

/// Model placeholder for consumer tests that do not read or change model
/// selection. Both operations panic with the oracle's error message at the
/// first unexpected dependency.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedModel;

impl Model for UnsupportedModel {
    fn current(&self) -> Option<ModelSelection> {
        panic!("{UNSUPPORTED_MODEL_ERROR}");
    }

    fn select(&self, _selection: ModelSelection) {
        panic!("{UNSUPPORTED_MODEL_ERROR}");
    }
}

/// Create an unsupported Model placeholder for structural Agent stubs.
pub fn unsupported_model() -> UnsupportedModel {
    UnsupportedModel
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection() -> ModelSelection {
        ModelSelection {
            provider: "mock".to_owned(),
            model: "mock".to_owned(),
            reasoning_effort: None,
        }
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support model selection")]
    fn rejects_reads() {
        unsupported_model().current();
    }

    #[test]
    #[should_panic(expected = "this test Agent does not support model selection")]
    fn rejects_selection_changes() {
        unsupported_model().select(selection());
    }
}
