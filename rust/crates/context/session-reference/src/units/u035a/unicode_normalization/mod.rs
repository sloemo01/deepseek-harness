//! Unicode normalization tables and algorithms vendored from
//! `unicode-normalization` 0.1.26 (Unicode 18.0.0), Apache-2.0/MIT.
//!
//! The workspace lock already contains that crate, but migration ownership
//! forbids editing the shared lockfile to add it as a direct dependency. The
//! exact upstream implementation is therefore carried inside this owned unit
//! so candidate search preserves the TypeScript `NFKD`/`NFKC` semantics.

#![allow(dead_code)]

mod decompose;
mod lookups;
mod normalize;
mod perfect_hash;
mod recompose;
mod tables;

/// Minimal quick-check vocabulary required by the generated tables.
pub(crate) mod quick_check {
    /// Normalization quick-check result used by generated table values.
    #[derive(Debug, Eq, PartialEq)]
    pub enum IsNormalized {
        /// Definitely normalized.
        Yes,
        /// Definitely not normalized.
        No,
        /// Further checks are necessary.
        Maybe,
    }
}

/// Character-level normalization operations used internally.
pub mod char {
    pub use super::lookups::canonical_combining_class;
    pub use super::normalize::{compose, decompose_canonical, decompose_compatible};
}

/// Unicode Normalization Form KD (compatibility decomposition).
pub fn nfkd(text: &str) -> String {
    decompose::Decompositions::new_compatible(text.chars()).collect()
}

/// Unicode Normalization Form KC (compatibility decomposition followed by canonical composition).
pub fn nfkc(text: &str) -> String {
    recompose::Recompositions::new_compatible(text.chars()).collect()
}
