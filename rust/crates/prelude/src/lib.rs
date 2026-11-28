//! Shared dependency prelude for migration crates.
//!
//! The scaffold centralizes common asynchronous, serialization, error, and
//! time dependencies so independently owned migration units do not need to
//! edit shared workspace files while the first Rust implementation is landing.

pub use anyhow;
pub use async_trait::async_trait;
pub use bytes;
pub use chrono;
pub use futures;
pub use serde;
pub use serde_json;
pub use thiserror;
pub use tokio;
pub use tracing;
pub use uuid;
pub use yaml_rust2;
