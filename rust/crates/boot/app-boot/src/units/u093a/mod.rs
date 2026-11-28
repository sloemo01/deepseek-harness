//! Native profile composition and Cordis boot.

mod environment;
mod profile;

pub use environment::{EnvironmentLayer, LaunchEnvironment, environment};
pub use profile::{
    BundleAdmission, ComposeProfile, Composition, PATCH_FILENAME, Platform, ProfileLayer,
    SkippedBundle, compose_profile, init_profile, profile_directory, resolve_home, template,
};

use dsh_cordis::js_bridge::{EvalScope, JsBridge};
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
    dsh_vendor_loader::units::u101b::activate(
        profile.tree.entries,
        registry,
        bridge,
        scope,
        required,
    )
    .await
}
