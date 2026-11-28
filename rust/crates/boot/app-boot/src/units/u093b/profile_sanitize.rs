//! Filesystem recovery for callers that own profile shutdown and write exclusion.
//!
//! Canonical owner surface for `packages/boot/app-boot/src/profile-sanitize.ts`.
//! The migration's first implementation lives in
//! [`crate::units::u093a::profile::sanitize_profile`] because the boot unit
//! owned the surrounding manifest primitives; this module re-exports that
//! implementation as the single native behavior, including the timestamped
//! backup collision ordinals, the ENOENT-noop absence path, and the
//! never-parse-patches guarantee. Integration passes are expected to reconcile
//! the units into one module.

pub use crate::units::u093a::profile::sanitize_profile;
