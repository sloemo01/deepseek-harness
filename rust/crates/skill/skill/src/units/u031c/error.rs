//! Typed skill failures shared by the registry, providers, and the `skill` tool.
//!
//! Rust port of `packages/skill/skill/src/error.ts`.

use dsh_prelude::thiserror;

/// Every [`SkillError`] code:
/// - `SKILL_NOT_FOUND`: no visible skill has the name, or it disappeared; the model picks another skill.
/// - `SKILL_NOT_MODEL_INVOCABLE`: the skill exists but its invocation policy excludes model calls.
/// - `SKILL_INVALID_DEFINITION`: a provider returned a candidate, definition, or catalog observation that violates the registry contract.
/// - `SKILL_READ_FAILED`: reading a skill file failed for a reason other than its absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillErrorCode {
    SkillNotFound,
    SkillNotModelInvocable,
    SkillInvalidDefinition,
    SkillReadFailed,
}

impl SkillErrorCode {
    /// Wire-stable code string, identical to the TypeScript constant.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SkillNotFound => "SKILL_NOT_FOUND",
            Self::SkillNotModelInvocable => "SKILL_NOT_MODEL_INVOCABLE",
            Self::SkillInvalidDefinition => "SKILL_INVALID_DEFINITION",
            Self::SkillReadFailed => "SKILL_READ_FAILED",
        }
    }
}

/// Typed skill failure; `code` is one of the [`SkillErrorCode`] constants.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct SkillError {
    pub message: String,
    pub code: SkillErrorCode,
}

impl SkillError {
    pub fn new(message: impl Into<String>, code: SkillErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}
