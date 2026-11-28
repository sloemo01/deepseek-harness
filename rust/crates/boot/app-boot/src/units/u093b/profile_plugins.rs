//! Installed profile dependencies and their bundle activation after package-manager operations.
//!
//! Canonical owner surface for `packages/boot/app-boot/src/profile-plugins.ts`.
//! The migration's first implementation of this file lives in
//! [`crate::units::u093a::profile_plugins`] because the boot unit's composition
//! flow needed it; this module re-exports that implementation as the single
//! native behavior. The reconciliation semantics — dependency-managed entries
//! disappearing when removed or de-declared, template entries retaining order
//! and duplicates, new bundle dependencies activating automatically, and
//! platform assertions failing before any selection write — are covered there.
//! Integration passes are expected to reconcile the units into one module.

pub use crate::units::u093a::profile_plugins::{
    ProfilePluginDependency, ProfilePluginInventory, ProfilePluginLocation,
    ProfilePluginReconciliation, node_platform, read_profile_plugins, reconcile_profile_plugins,
    write_profile_bundles,
};
