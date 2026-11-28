//! Mount wiring contracts of `client/mount.ts` and `client/index.ts`.
//!
//! The cordis slot/inject registrations are integration-layer machinery; this
//! module pins the exact registration constants and the plugin-change wiring so
//! the GPUI host adapter registers them verbatim.

/// Browser registries needed by the optional permission UI (`inject` in mount.ts).
pub const INJECT: &[&str] = &["remote", "slots", "locale", "configForms"];

/// Slot registrations mounted by `mountCuaPermissions`, in registration order.
pub const COMPOSER_SLOT: &str = "conversation.composer";
pub const COMPOSER_PRIORITY: i32 = -1;
pub const BUNDLE_CONFIG_SLOT: &str = "plugins.bundle.config";
pub const BUNDLE_ACTIVATION_SLOT: &str = "plugins.bundle.activation";
pub const OVERLAY_SLOT: &str = "shell.overlay";
pub const OVERLAY_ID: &str = "cua-permission-outcome";
pub const BUNDLE_KEY: &str = "@deepseek-ai/dsh-cua-bundle";
pub const WINDOWS_PROVIDER_MODULE: &str = "@deepseek-ai/dsh-cua-windows";
pub const PRESET_FORM: &str = "agent-preset-registry";
pub const PRESET_FIELD: &str = "selectedDefault";
pub const PRESET_VALUE: &str = "ptc";

/// The Windows provider probe: any enabled inventory entry with the Windows module name.
pub fn windows_provider_enabled(entries: &[(bool, String)]) -> bool {
    entries
        .iter()
        .any(|(enabled, module)| *enabled && module == WINDOWS_PROVIDER_MODULE)
}

/// Exact raw-tool prompt construction inputs documented in
/// `u045c::tool_registration`; re-exported here so the client adapter and host
/// provider share one prompt definition.
pub use crate::units::u045c::tool_registration::{
    CUA_PROMPT_SECTION_NAME, PROGRAM_DESCRIPTION, PROMPT_RETIREMENT,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_probe_requires_enabled_entry() {
        assert!(windows_provider_enabled(&[(
            true,
            "@deepseek-ai/dsh-cua-windows".into(),
        )]));
        assert!(!windows_provider_enabled(&[(
            false,
            "@deepseek-ai/dsh-cua-windows".into(),
        )]));
        assert!(!windows_provider_enabled(&[(true, "other".into())]));
    }
}
