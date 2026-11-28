//! Native profile composition and Cordis boot.

mod environment;
mod presets;
mod profile;

pub use environment::{EnvironmentLayer, LaunchEnvironment, environment};
pub use presets::register_presets;
pub use profile::{
    BundleAdmission, ComposeProfile, Composition, PATCH_FILENAME, Platform, ProfileLayer,
    SkippedBundle, compose_profile, init_profile, profile_directory, resolve_home, template,
};

use dsh_cordis::{
    Plugin,
    js_bridge::{EvalScope, JsBridge},
};
use dsh_prelude::{anyhow::Result, serde_json::json};
pub use dsh_vendor_loader::units::u101b::{
    Booted, LegacyModule, LegacyResolver, NativeFactory, Registry, StartupError,
};
use std::{path::Path, sync::Arc};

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
    let mut registry = registry.clone();
    dsh_bundle_web_app::units::u099c::register_web_startup(&mut registry);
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
    dsh_vendor_loader::units::u101b::activate_with(
        profile.tree.entries,
        &registry,
        bridge,
        scope,
        required,
        providers,
    )
    .await
}
