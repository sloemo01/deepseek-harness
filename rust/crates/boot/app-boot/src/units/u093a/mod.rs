//! Native Rust implementation of the application boot/package-composition
//! behavior owned by migration unit `u093a`.
//!
//! The module intentionally keeps the JavaScript-facing edges narrow. YAML is
//! parsed in the Cordis `!!js` dialect without evaluating expressions; legacy
//! evaluation stays behind `dsh_cordis::js_bridge`. Filesystem profile,
//! compatibility, environment, patch composition, and metadata behavior are
//! native Rust implementations of `packages/boot/app-boot`.

pub mod boot;
pub mod compatibility;
pub mod env;
pub mod patch;
pub mod profile;
pub mod profile_plugins;

pub use boot::{
    EntryOutcome, FAIL_LOUD_RELEASE_TIMEOUT_MS, FailLoudGuard, FailLoudProcess, FiberState,
    InactiveEntry, StartupEntryDiagnostic, StartupError, activation_diagnostic,
    audit_startup_entries, inactive_diagnostic, required_startup_entry_ids, startup_diagnostic,
};
pub use compatibility::{
    PROFILE_COMPATIBILITY_FILENAME, PluginCompatibility, ProfileCompatibility,
    evaluate_plugin_compatibility, is_exact_plugin_version, plugin_compatibility_warning,
    read_profile_compatibility, read_profile_version_exemptions, set_profile_version_exemption,
    validate_plugin_version_exemption,
};
pub use env::{
    BOOTSTRAP_NAMES, BOOTSTRAP_PREFIXES, EnvLayer, EnvLayerSource, LaunchEnvironmentSnapshot,
    is_bootstrap_only, is_home_layer_route_name, load_env, load_layered_env, parse_env,
};
pub use patch::{
    ConfigDumpLayer, PatchApplication, PatchDiagnostic, PatchEntryOwner, PatchOptions,
    anchor_inserted_plugin_names, apply_entry_patches, compose_entries, grouped_dump,
    load_optional_patches, load_overlay_patches, parse_patch_list, render_config_dump,
    resolve_config_path,
};
pub use profile::{
    LinkedRoot, PROFILE_PATCH_FILENAME, PROFILES_DIR, Profile, ProfileLayer, ProfileManifest,
    RuntimeResolution, RuntimeResolutionEntry, SkippedBundle, assert_bundle_platform,
    bundle_patch_files, bundle_patch_paths, init_profile, read_profile_manifest,
    remove_link_projections, report_skipped_bundles, resolve_profile_dir, sanitize_profile,
    write_profile_manifest,
};
pub use profile_plugins::{
    ProfilePluginDependency, ProfilePluginInventory, ProfilePluginLocation,
    ProfilePluginReconciliation, read_profile_plugins, reconcile_profile_plugins,
    write_profile_bundles,
};
