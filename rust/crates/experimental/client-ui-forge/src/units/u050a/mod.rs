//! Rust implementation of unified-patch parsing, review-layer classification,
//! and read-only Git porcelain parsers (`u050a`).
//!
//! The unit uses the shared forge vocabulary from `u044::types`, matching the
//! TypeScript package's single `types.ts` contract while keeping this lane's
//! assigned `diff.ts`, `layers.ts`, and `parse.ts` behavior independently
//! addressable during migration.

pub mod diff;
pub mod layers;
pub mod parse;
