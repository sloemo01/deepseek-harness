//! Browser composition root for the Rust/WASM web client.
//!
//! `boot` owns the generated wasm-bindgen entry and document boot contract;
//! `transport` owns browser carriers for the canonical Typert Remote protocol;
//! `app` owns the product conversation workspace composition.

pub mod app;
pub mod boot;
pub mod transport;
