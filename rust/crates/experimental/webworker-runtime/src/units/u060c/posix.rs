//! Thin two-argument adapters over the crate's POSIX path module
//! (`u052a::posix_path`), matching the call shape the shell sources use.

pub use crate::units::u052a::posix_path::{basename, dirname};

use crate::units::u052a::posix_path::resolve;

/// `resolve(base, path)` exactly as the oracle's posix `resolve` composes it.
pub fn resolve2(base: &str, path: &str) -> String {
    resolve(&[base, path])
}
