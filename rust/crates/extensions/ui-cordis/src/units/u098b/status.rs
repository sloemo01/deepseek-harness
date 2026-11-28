//! Shared status derivation over Host inventory and this page's Client live set.
//!
//! The behavior of `packages/extensions/ui-cordis/src/client/status.ts` is
//! implemented in [`crate::units::u098a`] over the same inventory row types;
//! this module re-exports it so the unit contract surface stays whole without
//! duplicating the derivation.

pub use crate::units::u098a::{CordisVisibleStatus, cordis_visible_status, package_of};
