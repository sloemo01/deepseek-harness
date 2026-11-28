//! Browser composition root for the Rust/WASM web client.
//!
//! `boot` owns the generated wasm-bindgen entry and document boot contract;
//! `transport` owns browser carriers for the canonical Typert Remote protocol.

pub mod boot;
pub mod transport;
