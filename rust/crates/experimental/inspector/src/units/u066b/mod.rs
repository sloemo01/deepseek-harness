//! Migration unit `u066b`: experimental Inspector shared protocol types,
//! validation, Cordis tree projection, network observation, and Worker CDP
//! domain logic.
//!
//! Scope sources: `packages/experimental/inspector/src/shared/{cdp,cordis,
//! network,bridge/messages/sources}` and `src/worker` protocol, parameter
//! validation, scaffold, realm-descriptor, and realm helper modules.
//!
//! Carriers that do not exist in the native tree (Node `worker_threads`, a
//! live JavaScript object runtime, and the Cordis event surface behind
//! `observeCordisTree`/`publishCordisTree`) are represented as traits or
//! explicit constructor parameters; every piece of wire format, validation,
//! projection, and parsing behavior those carriers fed is implemented here
//! with oracle-matched semantics.

pub mod cdp;
pub mod cordis;
pub mod identity;
pub mod network;
pub mod sources;
pub mod validation;
pub mod worker;
