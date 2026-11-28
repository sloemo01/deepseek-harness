//! Worker-owned bounded network capture.
//!
//! The exact behavior of `worker/inspection/network-store.ts` is already implemented in
//! the shared worker-state migration unit `u046b`; this unit re-exports that implementation
//! so Runtime/CDP integration can consume one canonical store rather than diverging through
//! a duplicate port.

pub use crate::units::u046b::network_store::*;
