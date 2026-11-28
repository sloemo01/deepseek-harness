//! Optional Computer Use composition marker.
//!
//! The TypeScript bundle intentionally exports no runtime values: its behavior is
//! composition metadata in `package.json`/`cordis.patch.yml`. This unit preserves
//! that empty public surface while giving the Rust crate a concrete documentation
//! anchor for packaging validation.

/// Bundle identifier used by profile composition manifests.
pub const BUNDLE_ID: &str = "experimental-cua-bundle";
