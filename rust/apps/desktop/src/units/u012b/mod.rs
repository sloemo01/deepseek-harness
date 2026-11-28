//! Desktop packaging, publication, runtime-preparation, macOS signing, and
//! installed-update qualification script behavior.

pub mod archive;
pub mod common;
pub mod development;
pub mod installed;
pub mod installer_locales;
pub mod macos;
pub mod packaging;
pub mod packaging_core;
pub mod prepare;
pub mod publication;
pub mod runtime;

pub use archive::*;
pub use common::*;
pub use development::*;
pub use installed::*;
pub use installer_locales::*;
pub use macos::*;
pub use packaging::*;
pub use packaging_core::*;
pub use prepare::*;
pub use publication::*;
pub use runtime::*;
