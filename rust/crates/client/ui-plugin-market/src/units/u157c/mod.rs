//! Migration unit `u157c`: `index.ts` — the browser plugin mounting contract
//! that contributes Discover to the Plugins page and keeps it current on Host
//! changes.
//!
//! - [`integration`] carries the injection list, registration names, the
//!   eight-language dictionary registration, the Host invalidation wiring,
//!   and the `PluginMarketMount` assembly over narrow cross-lane facades
//!   documented there.

pub mod integration;

#[cfg(test)]
mod tests;
