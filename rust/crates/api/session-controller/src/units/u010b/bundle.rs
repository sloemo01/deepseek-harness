//! Native replacement metadata for the package's tiny tsdown build shim.
//!
//! The TypeScript package built its browser/client bundle with
//! `clientBundle(import.meta.dirname, ['lib/types/index.js'], { hostPhase: true })`.
//! Rust has no TypeScript bundling phase; this constant records the one piece of
//! externally meaningful composition metadata so integration tooling can keep
//! host-phase ordering equivalent while assembling native crates.

/// Entry/type projection requested by the oracle tsdown shim.
pub const CLIENT_BUNDLE_ENTRIES: [&str; 1] = ["lib/types/index.js"];
/// Whether the oracle bundle participated in the Host build phase.
pub const CLIENT_BUNDLE_HOST_PHASE: bool = true;
