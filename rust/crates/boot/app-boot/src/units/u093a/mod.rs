//! Native Rust implementation of the application boot/package-composition
//! behavior owned by migration unit `u093a`.
//!
//! The module intentionally keeps the JavaScript-facing edges narrow. YAML is
//! parsed in the Cordis `!!js` dialect without evaluating expressions; legacy
//! evaluation stays behind `dsh_cordis::js_bridge`. Filesystem profile,
//! compatibility, environment, patch composition, and metadata behavior are
//! native Rust implementations of `packages/boot/app-boot`.

pub mod compatibility;
mod composition;
mod environment;
mod factories;
pub mod inventory;
mod persistence;
mod presets;
#[path = "boot.rs"]
pub mod startup;

pub use composition::{
    BundleAdmission, ComposeProfile, Composition, PATCH_FILENAME, Platform, ProfileLayer,
    SkippedBundle, compose_profile, embedded_bundle_patches, init_profile, profile_directory,
    resolve_home, template,
};
pub use environment::{EnvironmentLayer, LaunchEnvironment, environment};
pub use factories::{NativeAgentLoopService, register_core_factories};
pub use inventory::{
    BootDiffResolution, BootDiffRow, CompositionInventoryRow, CompositionResolution,
    EXPLICIT_LEGACY_ADMISSIONS, LegacyAdmission, boot_diff, inventory_composition,
    legacy_admission,
};
pub use persistence::register_persistence_backends;
pub use presets::{
    LoaderPresetMounter, prepare_preset_entries, register_preset_declarations, register_presets,
};

pub mod env;
pub mod patch;
pub mod profile;
pub mod profile_plugins;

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
    LinkedRoot, PROFILE_PATCH_FILENAME, PROFILES_DIR, Profile, ProfileManifest, RuntimeResolution,
    RuntimeResolutionEntry, assert_bundle_platform, bundle_patch_files, bundle_patch_paths,
    read_profile_manifest, remove_link_projections, report_skipped_bundles, resolve_bundle_dir,
    resolve_profile_dir, sanitize_profile, write_profile_manifest,
};
pub use profile_plugins::{
    ProfilePluginDependency, ProfilePluginInventory, ProfilePluginLocation,
    ProfilePluginReconciliation, read_profile_plugins, reconcile_profile_plugins,
    write_profile_bundles,
};
pub use startup::{
    EntryOutcome, FAIL_LOUD_RELEASE_TIMEOUT_MS, FailLoudGuard, FailLoudProcess, FiberState,
    InactiveEntry, StartupEntryDiagnostic, StartupError as StartupPolicyError,
    activation_diagnostic, audit_startup_entries, inactive_diagnostic, required_startup_entry_ids,
    startup_diagnostic,
};

pub use dsh_vendor_loader::units::u101b::{
    ActivationKind, Booted, LegacyModule, LegacyResolver, NativeFactory, Registry, StartupError,
};

use dsh_cordis::{
    EventPlane, EventPlaneProvider, Plugin,
    js_bridge::{EvalScope, JsBridge},
};
use dsh_prelude::{anyhow::Result, serde_json::json};
use std::{path::Path, sync::Arc};

/// Register every factory shipped by the composition root. Registrations are
/// defaults so an embedding launcher can install a narrower test double first.
pub fn register_builtin_factories(registry: &mut Registry) {
    register_preset_declarations(registry);
    register_persistence_backends(registry);
    register_core_factories(registry);
    dsh_bundle_acp_app::units::u103a::register_acp_startup(registry);
    dsh_bundle_sdk_app::units::u100b::register_sdk_app_startup(registry);
    dsh_bundle_web_app::units::u099c::register_web_startup(registry);
}

/// Mount the composed profile using the product's native factory registry.
pub async fn boot(
    profile: Composition,
    registry: &Registry,
    bridge: Arc<dyn JsBridge>,
    environment: &LaunchEnvironment,
    cwd: &Path,
    home: &Path,
    required: &[String],
) -> Result<Booted> {
    boot_with(
        profile,
        registry,
        bridge,
        environment,
        cwd,
        home,
        required,
        &[],
    )
    .await
}

/// Supply services owned by the launch process before the profile resolves.
pub async fn boot_with(
    profile: Composition,
    registry: &Registry,
    bridge: Arc<dyn JsBridge>,
    environment: &LaunchEnvironment,
    cwd: &Path,
    home: &Path,
    required: &[String],
    providers: &[&dyn Plugin],
) -> Result<Booted> {
    let scope = EvalScope {
        env: environment.values(),
        cwd: Some(cwd.to_owned()),
        dsh_home: Some(home.to_owned()),
        ..EvalScope::default()
    }
    .with_service(
        "profileContext",
        json!({
            "name": profile.name,
            "dir": profile.directory,
        }),
    );
    let mut preset_registry = registry.clone();
    register_preset_declarations(&mut preset_registry);
    let preset_mounter = Arc::new(LoaderPresetMounter::new(
        preset_registry,
        bridge.clone(),
        scope.clone(),
    ));
    let mut registry = registry.clone();
    register_presets(&mut registry, preset_mounter)?;
    register_persistence_backends(&mut registry);
    register_core_factories(&mut registry);
    dsh_bundle_acp_app::units::u103a::register_acp_startup(&mut registry);
    dsh_bundle_sdk_app::units::u100b::register_sdk_app_startup(&mut registry);
    dsh_bundle_web_app::units::u099c::register_web_startup(&mut registry);
    let event_plane = EventPlaneProvider::new(Arc::new(EventPlane::new()));
    let mut activation_providers: Vec<&dyn Plugin> = Vec::with_capacity(providers.len() + 1);
    activation_providers.push(&event_plane);
    activation_providers.extend_from_slice(providers);
    dsh_vendor_loader::units::u101b::activate_with(
        profile.tree.entries,
        &registry,
        bridge,
        scope,
        required,
        &activation_providers,
    )
    .await
}
