//! Profile discovery, initialization, and patch-layer composition.
//!
//! Canonical owner surface for `packages/boot/app-boot/src/profile.ts`. The
//! migration's first implementation of these primitives lives in
//! [`crate::units::u093a::profile`] because the boot orchestration unit needed
//! them; this module re-exports that implementation rather than duplicating it
//! and completes the oracle behaviors the boot unit did not need:
//!
//! - retired-bundle dropping inside directory loading, with manifest rewrite
//!   (`dropRetiredBundles`),
//! - installation-owned tuple normalization in `loadProfile`
//!   (`normalizeShippedProfile`),
//! - the `ProfileRuntimeResolution` successor computation
//!   (`computeLatestResolution`).
//!
//! Integration passes are expected to reconcile the two units into one module.

use crate::units::u093a::profile as impl_;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub use impl_::{
    EmptyProfileTemplateCatalog, LinkedRoot, PROFILE_PATCH_FILENAME, PROFILES_DIR, Profile,
    ProfileLayer, ProfileManifest, ProfileTemplateCatalog, RuntimeResolution,
    RuntimeResolutionEntry, RuntimeResolutionScope, SkippedBundle, UnsupportedBundlePlatformError,
    assert_bundle_platform, bundle_patch_files, bundle_patch_paths, create_runtime_resolution,
    init_profile, package_dir_from_anchor, read_patch_file, read_profile_manifest,
    remove_link_projections, report_skipped_bundles, resolve_bundle_dir, resolve_profile_dir,
    skipped_bundle_lines, write_profile_manifest,
};

/// Compose patch layers into the effective entry list over an empty root — the
/// same single apply-entry-patches call the boot include makes, so flag
/// derivation and config dumps see exactly what mounts.
pub use crate::units::u093a::patch::compose_entries;

/// The official-bundle catalog the launcher wires in. The TypeScript oracle
/// reads `INSTALLATION_OWNED_PROFILE_TUPLES`, `PROFILE_TEMPLATES`, and
/// `RETIRED_BUNDLES` from `@deepseek-ai/dsh-official-bundles`; the native
/// catalog crate supplies them through this boundary rather than app-boot
/// duplicating cross-lane data.
pub trait ProfileCatalog: Send + Sync {
    /// Shipped template bundle list for a profile name, when one exists.
    fn template_bundles(&self, profile_name: &str) -> Option<Vec<String>>;
    /// Bundles retired by the installation; dropped from every profile on load.
    fn retired_bundles(&self) -> BTreeSet<String> {
        BTreeSet::new()
    }
    /// The exact bundle tuple an installation-owned profile shipped with, when
    /// the profile is installation-owned.
    fn installation_owned_tuple(&self, profile_name: &str) -> Option<Vec<String>> {
        None
    }
}

/// Blanket catalog over the boot unit's template trait: installations without
/// tuple data never normalize shipped profiles.
pub struct TemplateOnlyCatalog<'a>(pub &'a dyn ProfileTemplateCatalog);

impl ProfileCatalog for TemplateOnlyCatalog<'_> {
    fn template_bundles(&self, profile_name: &str) -> Option<Vec<String>> {
        self.0.template_bundles(profile_name)
    }

    fn retired_bundles(&self) -> BTreeSet<String> {
        self.0.retired_bundles()
    }
}

/// Return whether two bundle lists have the same values in the same order.
fn same_bundles(left: &[String], right: &[String]) -> bool {
    left == right
}

/// Remove retired bundles from a profile's bundle list, writing the manifest
/// back only when it listed one. Mirrors `dropRetiredBundles`.
pub fn drop_retired_bundles(
    dir: &Path,
    manifest: &ProfileManifest,
    catalog: &dyn ProfileCatalog,
) -> Result<ProfileManifest, String> {
    let retired = catalog.retired_bundles();
    let bundles = manifest.bundles();
    let kept: Vec<String> = bundles
        .iter()
        .filter(|bundle| !retired.contains(*bundle))
        .cloned()
        .collect();
    if kept.len() == bundles.len() {
        return Ok(manifest.clone());
    }
    let normalized = manifest.with_bundles(&kept);
    write_profile_manifest(dir, &normalized).map_err(|error| error.to_string())?;
    Ok(normalized)
}

/// Normalize an exact installation-owned bundle tuple to its shipped template,
/// preserving all other manifest fields. Other bundle lists remain untouched.
/// Mirrors `normalizeShippedProfile`.
pub fn normalize_shipped_profile(
    name: &str,
    dir: &Path,
    manifest: &ProfileManifest,
    catalog: &dyn ProfileCatalog,
) -> Result<ProfileManifest, String> {
    let installation_owned = catalog.installation_owned_tuple(name);
    let template = catalog.template_bundles(name);
    let bundles = manifest.bundles();
    let has_bundles = manifest
        .dsh
        .as_ref()
        .and_then(|dsh| dsh.get("profile"))
        .and_then(|profile| profile.get("bundles"))
        .is_some();
    let Some(template) = template else {
        return Ok(manifest.clone());
    };
    if !has_bundles {
        return Ok(manifest.clone());
    }
    let is_retired_tuple = installation_owned
        .as_ref()
        .is_some_and(|tuple| same_bundles(&bundles, tuple));
    if !is_retired_tuple {
        return Ok(manifest.clone());
    }
    let normalized = manifest.with_bundles(&template);
    write_profile_manifest(dir, &normalized).map_err(|error| error.to_string())?;
    Ok(normalized)
}

/// Load an already initialized profile directory with the oracle's full
/// semantics: retired bundles are removed from the stored bundle list first,
/// rewriting the manifest when it listed one. Unreadable bundles, unsupported
/// host platforms, and unexempted incompatible bundles are skipped without
/// changing the manifest and listed in `skipped_bundles`; nothing is printed.
///
/// * `user_layer` — false skips reading `cordis.patch.yml`.
pub fn load_profile_directory_full(
    bin_name: &str,
    dir: &Path,
    install_anchor: &Path,
    user_layer: bool,
    catalog: &dyn ProfileCatalog,
) -> Result<Profile, String> {
    let manifest = read_profile_manifest(bin_name, dir)?;
    // The rewrite lands before the underlying loader rereads the manifest, so
    // the dropped bundle list governs the whole composition.
    drop_retired_bundles(dir, &manifest, catalog)?;
    impl_::load_profile_directory(bin_name, dir, install_anchor, user_layer)
}

/// Load a profile with the oracle's full `loadProfile` semantics: resolve every
/// `dsh.profile.bundles` entry to its patch layer and parse the profile's own
/// patch file. Missing profiles initialize from the shipped template when the
/// catalog knows one; link projections are removed and installation-owned
/// tuples normalize to their shipped templates before loading.
pub fn load_profile_full(
    bin_name: &str,
    name: &str,
    install_anchor: &Path,
    home: &Path,
    user_layer: bool,
    catalog: &dyn ProfileCatalog,
) -> Result<Profile, String> {
    let dir = resolve_profile_dir(name, home)?;
    if !dir.join("package.json").exists() {
        let Some(bundles) = catalog.template_bundles(name) else {
            return Err(format!(
                "{bin_name}: profile {} does not exist; create it with 'dsh plugin --profile {name} add <package>'",
                serde_json::to_string(name).unwrap_or_default()
            ));
        };
        init_profile(&dir, &bundles).map_err(|error| error.to_string())?;
    }
    remove_link_projections(&dir).map_err(|error| error.to_string())?;
    let manifest = read_profile_manifest(bin_name, &dir)?;
    normalize_shipped_profile(name, &dir, &manifest, catalog)?;
    load_profile_directory_full(bin_name, &dir, install_anchor, user_layer, catalog)
}

/// A runtime resolution that remembers the inputs it was computed from, mirroring
/// the oracle's `ProfileRuntimeResolution`. Worker environment data carries only
/// its fields; the inputs stay private to the thread that computed it.
#[derive(Debug, Clone)]
pub struct ProfileRuntimeResolution {
    /// The immutable package table.
    pub table: RuntimeResolution,
    install_anchor: PathBuf,
    home: PathBuf,
    profile_dir: Option<PathBuf>,
}

impl ProfileRuntimeResolution {
    /// Compute the resolution and retain its inputs for successor computation.
    pub fn create(
        install_anchor: &Path,
        profile: Option<&Profile>,
        home: &Path,
    ) -> Result<Self, String> {
        let table = create_runtime_resolution(install_anchor, profile, home)?;
        Ok(Self {
            table,
            install_anchor: install_anchor.to_path_buf(),
            home: home.to_path_buf(),
            profile_dir: profile.map(|profile| profile.dir.clone()),
        })
    }

    /// Compute the latest generation from the same installation, profile
    /// directory, and Harness home, rereading the profile's manifest, bundle
    /// selection, and installed packages from disk, without retaining synthetic
    /// layers. With no profile directory the installation-scope resolution is recomputed.
    pub fn compute_latest_resolution(&self) -> Result<Self, String> {
        match &self.profile_dir {
            Some(dir) => {
                let profile =
                    impl_::load_profile_directory("dsh", dir, &self.install_anchor, true)?;
                Self::create(&self.install_anchor, Some(&profile), &self.home)
            }
            None => Self::create(&self.install_anchor, None, &self.home),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestCatalog {
        retired: BTreeSet<String>,
        tuples: Vec<(String, Vec<String>)>,
        templates: Vec<(String, Vec<String>)>,
    }

    impl ProfileCatalog for TestCatalog {
        fn template_bundles(&self, profile_name: &str) -> Option<Vec<String>> {
            self.templates
                .iter()
                .find(|(name, _)| name == profile_name)
                .map(|(_, bundles)| bundles.clone())
        }

        fn retired_bundles(&self) -> BTreeSet<String> {
            self.retired.clone()
        }

        fn installation_owned_tuple(&self, profile_name: &str) -> Option<Vec<String>> {
            self.tuples
                .iter()
                .find(|(name, _)| name == profile_name)
                .map(|(_, bundles)| bundles.clone())
        }
    }

    #[test]
    fn drop_retired_rewrites_only_when_listed() {
        let catalog = TestCatalog {
            retired: BTreeSet::from(["old-bundle".to_owned()]),
            tuples: Vec::new(),
            templates: Vec::new(),
        };
        let dir = std::env::temp_dir().join(format!("dsh-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = ProfileManifest {
            name: Some("x".into()),
            dsh: Some(serde_json::json!({"profile": {"bundles": ["old-bundle", "kept"]}})),
            ..Default::default()
        };
        write_profile_manifest(&dir, &manifest).unwrap();
        let updated = drop_retired_bundles(&dir, &manifest, &catalog).unwrap();
        assert_eq!(updated.bundles(), vec!["kept".to_string()]);
        let reread = read_profile_manifest("dsh", &dir).unwrap();
        assert_eq!(reread.bundles(), vec!["kept".to_string()]);
        // No retired bundle listed: manifest untouched.
        let untouched = drop_retired_bundles(&dir, &reread, &catalog).unwrap();
        assert_eq!(untouched.bundles(), vec!["kept".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shipped_tuple_normalizes_to_template() {
        let catalog = TestCatalog {
            retired: BTreeSet::new(),
            tuples: vec![("headless".into(), vec!["a".into(), "b".into()])],
            templates: vec![("headless".into(), vec!["a".into(), "c".into()])],
        };
        let dir = std::env::temp_dir().join(format!("dsh-test-norm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = ProfileManifest {
            name: Some("x".into()),
            dsh: Some(serde_json::json!({"profile": {"bundles": ["a", "b"]}})),
            ..Default::default()
        };
        let normalized = normalize_shipped_profile("headless", &dir, &manifest, &catalog).unwrap();
        assert_eq!(normalized.bundles(), vec!["a".to_string(), "c".to_string()]);
        // A user-modified tuple is not normalized.
        let custom = ProfileManifest {
            dsh: Some(serde_json::json!({"profile": {"bundles": ["a"]}})),
            ..Default::default()
        };
        let kept = normalize_shipped_profile("headless", &dir, &custom, &catalog).unwrap();
        assert_eq!(kept.bundles(), vec!["a".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
