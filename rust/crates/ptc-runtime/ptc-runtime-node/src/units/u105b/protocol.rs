//! Program control-protocol vocabulary owned by this unit.
//!
//! The concrete serde shapes and hostile-result validation were already
//! implemented in `u105a` because its process-boundary files consume them.
//! This module is the u105b-facing home for the same contract; keeping one
//! implementation avoids divergent wire interpretations while preserving the
//! assigned source ownership surface.

pub use crate::units::u105a::protocol::{
    BindingErrorClassDecl, BindingResult, PROGRAM_PROTOCOL_VERSION, ProgramBootData,
    ProgramNamespace, ProgramResult, ProgramTerminalError, ProgramTerminalErrorKind,
    ReadProgramResult, read_program_result,
};
