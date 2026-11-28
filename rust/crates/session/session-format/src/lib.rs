//! Rust migration crate for `packages/session/session-format`.
//!
//! Provides canonical generation filenames, generation classification/selection,
//! and adjacent migration chain planning outside generated `units`.

pub mod units;

pub mod error;
pub mod filename;
pub mod generation;

pub use error::SessionFormatError;
pub use filename::{parse_session_format_log_filename, session_format_log_filename};
pub use generation::{
    GenerationEntry, GenerationStatus, SessionFormatChain, SessionFormatMigrationDescriptor,
    SessionFormatRecovery, classify_generation, select_highest_generation,
};
