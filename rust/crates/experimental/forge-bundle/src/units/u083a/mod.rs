//! Experimental forge panel composition marker.
//!
//! The TypeScript runtime composition is intentionally row-only in
//! `cordis.patch.yml`; there is no product behavior in the package body. In the
//! native tree this unit owns the stable composition vocabulary so profiles can
//! refer to one documented plugin name without hardcoding provider internals.

/// Native plugin name used by experimental forge composition profiles.
pub const PLUGIN_NAME: &str = "forge-bundle";

/// Slots the composition contributes. The rows themselves are configuration,
/// not hidden defaults, because experimental delivery is opt-in.
pub const SLOTS: &[&str] = &["sidebar.forges", "session.change-requests"];

/// Validate that a profile contribution names only supported forge slots.
pub fn validate_slot(slot: &str) -> Result<(), String> {
    if SLOTS.contains(&slot) {
        Ok(())
    } else {
        Err(format!(
            "forge-bundle: unsupported composition slot {slot:?}"
        ))
    }
}

/// Empty native plugin body. Registration remains an effect in the composing
/// profile; this function intentionally performs no hidden global registration.
pub fn apply() {}
