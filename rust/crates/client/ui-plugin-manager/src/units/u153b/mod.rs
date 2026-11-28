//! Plugin-manager client state, navigation and localized presentation.

pub mod effects;
mod install;
mod locale_de;
mod locale_en;
mod locale_es;
mod locale_fr;
mod locale_ja;
mod locale_pt;
mod locale_ru;
mod locale_zh;
mod locales;
pub mod manager;
pub mod model;
pub mod navigation;
pub mod presentation;
pub mod protocol;
mod sanitize;
pub mod state;
pub mod wire;

pub use install::{asks_mirror, github_recovery_registry, offered_registries, registry_key};
pub use sanitize::sanitize_install_input;

#[cfg(test)]
mod tests;
