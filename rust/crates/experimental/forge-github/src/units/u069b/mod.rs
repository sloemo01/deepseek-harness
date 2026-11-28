//! Native GitHub forge behavior for pull-request URLs, reviews, review
//! threads, viewed-file marks, viewer lists, and the provider that composes
//! them.
//!
//! The module boundary mirrors the TypeScript package. Transport concerns are
//! isolated behind object-safe runner/reader/writer traits so tests and the
//! provider can share exactly the same behavior without shell interpolation.

pub mod common;
pub mod provider;
pub mod pull_request_node;
pub mod review;
pub mod review_writes;
pub mod threads;
pub mod urls;
pub mod viewed;
pub mod viewer;
