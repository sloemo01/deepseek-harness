//! Migration unit `u019b`: the plugin market index generator.
//!
//! The implementation is platform-neutral Rust. It preserves the reference
//! generator's source-list parsing, npm/Git discovery, immutable caching,
//! display metadata extraction, metric collection, atomic output writes, and
//! command-line exit-status contract without executing package code.

pub mod cli;
pub mod fetchers;
pub mod files;
pub mod generate;
pub mod market;
pub mod metadata;
pub mod metrics;
pub mod packages;
pub mod sources;

pub use cli::{bin_main, main};
pub use files::PackageFiles;
pub use generate::{GenerateOptions, GenerateResult, generate};
pub use sources::{Source, parse_sources};
