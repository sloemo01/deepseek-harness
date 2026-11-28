//! Installed profile dependency inventory and bundle activation reconciliation.

use super::profile::{
    ProfileManifest, assert_bundle_platform, read_profile_manifest, resolve_bundle_dir,
    write_profile_manifest,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Profile directory and installation used by the shared bundle resolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePluginLocation {
    pub bin_name: String,
    pub profile_dir: PathBuf,
    /// Absolute package.json path of the owning dsh installation.
    pub install_anchor: PathBuf,
}

/// One dependency under its package-manager key, including npm aliases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilePluginDependency {
    pub name: String,
    /// Installed version, or the dependency spec when installed metadata is unavailable.
    pub version: String,
    /// Whether the package selected by the bundle resolver declares a patch.
    pub bundle: bool,
    /// Whether the dependency appears in the profile's active bundle list.
    pub enabled: bool,
}

/// Profile manifest and dependencies in manifest order.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfilePluginInventory {
    pub manifest: ProfileManifest,
    pub dependencies: Vec<ProfilePluginDependency>,
}

/// Result of reconciling bundle activation after a successful package operation.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfilePluginReconciliation {
    pub plugins: ProfilePluginInventory,
    /// Newly added ordinary dependencies, for optional caller-owned diagnostics.
    pub added_plain_dependencies: Vec<String>,
}

fn optional_manifest(bin_name: &str, package_dir: PathBuf) -> Option<ProfileManifest> {
    read_profile_manifest(bin_name, &package_dir).ok()
}

fn bundle_manifest(location: &ProfilePluginLocation, name: &str) -> Option<ProfileManifest> {
    let package_dir = resolve_bundle_dir(
        &location.bin_name,
        name,
        &location.install_anchor,
        &location.profile_dir,
    )
    .ok()?;
    optional_manifest(&location.bin_name, package_dir)
}

/// Node platform spelling (`process.platform`) for the Rust host.
pub fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// Read installed versions and bundle declarations without requiring loadable plugin code.
pub fn read_profile_plugins(
    location: &ProfilePluginLocation,
) -> Result<ProfilePluginInventory, String> {
    let manifest = read_profile_manifest(&location.bin_name, &location.profile_dir)?;
    let bundles = manifest.bundles();
    let dependencies = manifest
        .dependencies
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|(name, spec)| {
            let installed = optional_manifest(
                &location.bin_name,
                location.profile_dir.join("node_modules").join(&name),
            );
            let bundle = bundle_manifest(location, &name)
                .and_then(|manifest| manifest.bundle().cloned())
                .is_some_and(|bundle| bundle.get("patch").is_some());
            ProfilePluginDependency {
                version: installed
                    .and_then(|installed| installed.version)
                    .unwrap_or(spec),
                bundle,
                enabled: bundles.contains(&name),
                name,
            }
        })
        .collect();
    Ok(ProfilePluginInventory {
        manifest,
        dependencies,
    })
}

/// Write a bundle list while preserving the supplied profile's other metadata.
pub fn write_profile_bundles(
    profile_dir: &std::path::Path,
    manifest: &ProfileManifest,
    bundles: &[String],
) -> Result<ProfileManifest, String> {
    let updated = manifest.with_bundles(bundles);
    write_profile_manifest(profile_dir, &updated).map_err(|error| error.to_string())?;
    Ok(updated)
}

/// Reconcile installed bundle declarations after a successful package-manager operation.
pub fn reconcile_profile_plugins(
    location: &ProfilePluginLocation,
    before: &ProfilePluginInventory,
    preserve_disabled: bool,
) -> Result<ProfilePluginReconciliation, String> {
    let after = read_profile_plugins(location)?;
    let before_names: BTreeSet<String> = before
        .dependencies
        .iter()
        .map(|dependency| dependency.name.clone())
        .collect();
    let after_names: BTreeSet<String> = after
        .dependencies
        .iter()
        .map(|dependency| dependency.name.clone())
        .collect();
    let bundle_names: BTreeSet<String> = after
        .dependencies
        .iter()
        .filter(|dependency| dependency.bundle)
        .map(|dependency| dependency.name.clone())
        .collect();
    let disabled: BTreeSet<String> = if preserve_disabled {
        before
            .dependencies
            .iter()
            .filter(|dependency| dependency.bundle && !dependency.enabled)
            .map(|dependency| dependency.name.clone())
            .collect()
    } else {
        BTreeSet::new()
    };
    let previous = after.manifest.bundles();
    let mut bundles: Vec<String> = previous
        .iter()
        .filter(|name| {
            (!(before_names.contains(*name) || after_names.contains(*name)))
                || bundle_names.contains(*name)
        })
        .cloned()
        .collect();
    for dependency in &after.dependencies {
        if dependency.bundle
            && !disabled.contains(&dependency.name)
            && !bundles.contains(&dependency.name)
        {
            let manifest = bundle_manifest(location, &dependency.name);
            assert_bundle_platform(
                manifest
                    .as_ref()
                    .and_then(|m| m.bundle())
                    .and_then(|b| b.get("platforms")),
                node_platform(),
            )?;
            bundles.push(dependency.name.clone());
        }
    }
    let changed = bundles != previous;
    let manifest = if changed {
        write_profile_bundles(&location.profile_dir, &after.manifest, &bundles)?
    } else {
        after.manifest.clone()
    };
    Ok(ProfilePluginReconciliation {
        plugins: ProfilePluginInventory {
            manifest,
            dependencies: after
                .dependencies
                .iter()
                .cloned()
                .map(|mut dependency| {
                    dependency.enabled = bundles.contains(&dependency.name);
                    dependency
                })
                .collect(),
        },
        added_plain_dependencies: after
            .dependencies
            .iter()
            .filter(|dependency| !dependency.bundle && !before_names.contains(&dependency.name))
            .map(|dependency| dependency.name.clone())
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_platform_uses_node_spellings() {
        assert!(matches!(
            node_platform(),
            "darwin"
                | "linux"
                | "win32"
                | "freebsd"
                | "openbsd"
                | "netbsd"
                | "aix"
                | "android"
                | "sunos"
                | "cygwin"
                | "haiku"
        ));
    }
}
