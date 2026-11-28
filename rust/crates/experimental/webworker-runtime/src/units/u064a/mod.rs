//! Migration unit `u064a`: the page half of the worker tunnel and the
//! ES-module-to-CommonJS lowering transform.
//!
//! Oracle files:
//! - `packages/experimental/webworker-runtime/src/client/client.ts`
//! - `packages/experimental/webworker-runtime/src/compile/transform.ts`

pub mod client;
pub mod frames;
pub mod transform;
