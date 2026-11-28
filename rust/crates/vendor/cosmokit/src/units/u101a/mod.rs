//! Rust port of `vendor/cosmokit` unit `u101a`.
//!
//! JavaScript is dynamically typed; this port exposes the same operations in
//! Rust-shaped generic helpers for typed arrays/maps and in `serde_json::Value`
//! helpers for runtime plugin/configuration data. Volatile config references
//! are first-class values rather than symbol-branded objects.

pub mod array;
pub mod misc;
pub mod string;
pub mod time;
pub mod types;
pub mod volatile;

pub use array::*;
pub use misc::*;
pub use string::*;
pub use time::*;
pub use types::*;
pub use volatile::*;
