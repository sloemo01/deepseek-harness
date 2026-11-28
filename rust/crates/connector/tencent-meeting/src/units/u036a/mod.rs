//! Tencent Meeting connector: managed `tmeet` location, account operations,
//! upstream-guide pin, localized Plugins-page presentation, and registration seam.

pub mod account;
pub mod directory;
pub mod locales;
pub mod plugin;
pub mod presentation;
pub mod skills;
pub mod types;

pub use account::*;
pub use directory::*;
pub use locales::*;
pub use plugin::*;
pub use presentation::*;
pub use skills::*;
pub use types::*;

/// Provider and package identifiers preserved from the initial migration unit.
pub const PROVIDER: &str = plugin::NAME;
pub const PACKAGE_NAME: &str = presentation::TENCENT_MEETING_PACKAGE;

#[cfg(test)]
mod tests;
