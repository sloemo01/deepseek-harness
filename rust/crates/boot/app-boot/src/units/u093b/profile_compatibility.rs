//! Profile-local compatibility permissions readable before any Cordis plugins load.
//!
//! Canonical owner surface for `packages/boot/app-boot/src/profile-compatibility.ts`.
//! The migration's first implementation of this file lives in
//! [`crate::units::u093a::compatibility`] because the boot unit's preflight
//! needed it; this module re-exports that implementation as the single native
//! behavior rather than duplicating security-sensitive version logic.
//! Integration passes are expected to reconcile the units into one module.

pub use crate::units::u093a::compatibility::{
    PROFILE_COMPATIBILITY_FILENAME, PluginCompatibility, ProfileCompatibility,
    evaluate_plugin_compatibility, is_exact_plugin_version, plugin_compatibility_warning,
    read_profile_compatibility, read_profile_version_exemptions, set_profile_version_exemption,
    validate_plugin_version_exemption,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_versions_are_canonical() {
        assert!(is_exact_plugin_version("1.2.3"));
        assert!(is_exact_plugin_version("1.2.3+build.1"));
        assert!(!is_exact_plugin_version("^1.2.3"));
        assert!(!is_exact_plugin_version("1.2"));
        assert!(!is_exact_plugin_version(" 1.2.3"));
    }

    #[test]
    fn exemption_validation_requires_exact_identities() {
        assert!(validate_plugin_version_exemption("name@1.0.0", "0.1.5").is_ok());
        assert!(validate_plugin_version_exemption("@scope/name@1.0.0", "0.1.5").is_ok());
        assert!(validate_plugin_version_exemption("name@^1.0.0", "0.1.5").is_err());
        assert!(validate_plugin_version_exemption("name", "0.1.5").is_err());
        assert!(validate_plugin_version_exemption("name@1.0.0", "latest").is_err());
    }
}
