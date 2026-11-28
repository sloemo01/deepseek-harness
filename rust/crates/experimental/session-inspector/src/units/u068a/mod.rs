//! Migration unit `u068a`.
//!
//! Session Inspector plugin surface: complete eight-language dictionaries and the
//! session-scoped sidebar contribution contract consumed by the native shell.

pub mod locales;
pub mod plugin;

pub use locales::*;
pub use plugin::*;
