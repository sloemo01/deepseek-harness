//! Error types for Session format generation and migration rules.
//!
//! Matches `packages/session/session-format/src/error.ts`.

use dsh_prelude::thiserror;

/// Errors raised by Session format filename, generation, and migration chain rules.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionFormatError {
    #[error("{subject} must be a non-negative safe integer, got {value}")]
    InvalidVersion { subject: String, value: u64 },
    #[error("session migration name must be a non-empty string")]
    EmptyMigrationName,
    #[error("{name} must declare adjacent v{from}->v{expected_to}, got v{to}")]
    NonAdjacentMigration {
        name: String,
        from: u64,
        to: u64,
        expected_to: u64,
    },
    #[error("session migration v{from}->v{to} is duplicated")]
    DuplicateMigration { from: u64, to: u64 },
    #[error("session migration name \"{0}\" is duplicated")]
    DuplicateMigrationName(String),
    #[error("session migration v{from}->v{to} is missing")]
    MissingMigration { from: u64, to: u64 },
    #[error("session migration from v{from} does not lead to current v{current}")]
    OrphanMigration { from: u64, current: u64 },
    #[error("stored session uses newer format v{stored}; this build writes v{current}")]
    UnsupportedNewerVersion { stored: u64, current: u64 },
    #[error("unsupported session migration: {0}")]
    UnsupportedMigration(String),
    #[error("{0}")]
    Format(String),
}
