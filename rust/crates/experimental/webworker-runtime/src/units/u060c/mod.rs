//! Migration unit `u060c`: the worker shell's interpreter, its file and text
//! program tables, and the shared VFS storage types.
//!
//! Oracle files:
//! - `packages/experimental/webworker-runtime/src/shell/interpret.ts`
//! - `packages/experimental/webworker-runtime/src/shell/programs/files.ts`
//! - `packages/experimental/webworker-runtime/src/shell/programs/text.ts`
//! - `packages/experimental/webworker-runtime/src/storage/types.ts`
//!
//! The interpreter's oracle depends on the shell's shared types, expansion,
//! option parsing, and fs-access helpers (`shell/types.ts`, `shell/expand.ts`,
//! `shell/fs-access.ts`, `shell/programs/options.ts`), which other migration
//! units own. Because those units are independent parallel ports, this unit
//! carries its own faithful port of each helper it consumes; integration is
//! expected to deduplicate them behind one shared module. The builtins table
//! (`shell/programs/builtins.ts`) and the command-table assembly
//! (`shell/programs/index.ts`) are owned by other units and are not duplicated
//! here: [`shell_types::ShellProgram`] tables compose by simple map merge.

pub mod expand;
pub mod fs_access;
pub mod host_fs;
pub mod interpret;
pub mod options;
pub mod posix;
pub mod programs_files;
pub mod programs_text;
pub mod shell_parse;
pub mod shell_types;
pub mod storage_types;

#[cfg(test)]
mod tests;
