//! Profile discovery, initialization, patch-layer composition, and filesystem recovery.

use super::compatibility::{
    evaluate_plugin_compatibility, plugin_compatibility_warning, read_profile_version_exemptions,
};
use super::patch::{load_overlay_patches, parse_patch_list};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Directory under the Harness home holding every profile.
pub const PROFILES_DIR: &str = "profiles";
/// The user patch layer inside a profile directory.
pub const PROFILE_PATCH_FILENAME: &str = "cordis.patch.yml";

const PROFILE_PATCH_TEMPLATE: &str = "# Your patch layer for this dsh profile, applied after every bundle layer:\n# a top-level YAML array of loader patch entries (id-targeted config\n# overrides, disables, and insert lists; `!!js` expressions allowed).\n[]\n";
const PROFILE_PNPM_WORKSPACE: &str =
    "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n";
const LINK_PROJECTION_DIR: &str = ".dsh-module-fallback";

/// Package metadata accepted by the profile reader. Unknown package.json
/// fields are retained byte-for-byte in `extra`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileManifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<BTreeMap<String, String>>,
    #[serde(
        default,
        rename = "peerDependencies",
        skip_serializing_if = "Option::is_none"
    )]
    pub peer_dependencies: Option<BTreeMap<String, String>>,
    #[serde(
        default,
        rename = "optionalDependencies",
        skip_serializing_if = "Option::is_none"
    )]
    pub optional_dependencies: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ProfileManifest {
    pub fn bundles(&self) -> Vec<String> {
        self.dsh
            .as_ref()
            .and_then(|dsh| dsh.get("profile"))
            .and_then(|profile| profile.get("bundles"))
            .and_then(Value::as_array)
            .map(|bundles| {
                bundles
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn bundle(&self) -> Option<&Value> {
        self.dsh.as_ref()?.get("bundle")
    }

    pub fn dependency_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for dependencies in [
            &self.dependencies,
            &self.peer_dependencies,
            &self.optional_dependencies,
        ]
        .into_iter()
        .flatten()
        {
            names.extend(dependencies.keys().cloned());
        }
        names
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    pub fn with_bundles(&self, bundles: &[String]) -> Self {
        let mut manifest = self.clone();
        let mut dsh = manifest
            .dsh
            .take()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let mut profile = dsh
            .get("profile")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        profile.insert(
            "bundles".into(),
            Value::Array(bundles.iter().cloned().map(Value::String).collect()),
        );
        dsh.insert("profile".into(), Value::Object(profile));
        manifest.dsh = Some(Value::Object(dsh));
        manifest
    }
}

/// One resolved bundle layer of a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileLayer {
    pub package_name: String,
    pub package_dir: PathBuf,
    pub patch_paths: Vec<PathBuf>,
    pub patches: Vec<Value>,
}

/// A loaded profile: resolved bundle layers plus the user's own patch layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub dir: PathBuf,
    pub layers: Vec<ProfileLayer>,
    pub patch_path: PathBuf,
    pub patches: Vec<Value>,
    pub skipped_bundles: Vec<SkippedBundle>,
}

/// A selected bundle the profile could not load or admit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedBundle {
    pub package_name: String,
    pub reason: String,
}

/// One package the runtime resolution supplies at the interception layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeResolutionEntry {
    pub name: String,
    pub package_dir: PathBuf,
    pub version: Option<String>,
    pub declarer: PathBuf,
    pub scope: RuntimeResolutionScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeResolutionScope {
    Installation,
    Profile,
}

/// A profile node_modules entry linked outside the shared profiles tree and active profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedRoot {
    pub name: String,
    pub real_path: PathBuf,
}

/// Complete immutable package table for one profile launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeResolution {
    pub profiles_dir: PathBuf,
    pub profile_dir: Option<PathBuf>,
    pub local_package_names: Vec<String>,
    pub entries: Vec<RuntimeResolutionEntry>,
    pub linked_roots: Vec<LinkedRoot>,
}

/// Print/return each skipped bundle once. Loading itself never prints.
pub fn skipped_bundle_lines(bin_name: &str, profile: &Profile) -> Vec<String> {
    profile
        .skipped_bundles
        .iter()
        .map(|skipped| {
            format!(
                "{bin_name}: skipping profile bundle {}: {}",
                serde_json::to_string(&skipped.package_name).unwrap_or_default(),
                skipped.reason
            )
        })
        .collect()
}

/// Print each skipped bundle once, as launchers do at startup.
pub fn report_skipped_bundles(bin_name: &str, profile: &Profile) {
    for line in skipped_bundle_lines(bin_name, profile) {
        eprintln!("{line}");
    }
}

/// Validate and resolve a profile directory below the Harness home.
pub fn resolve_profile_dir(name: &str, home: &Path) -> Result<PathBuf, String> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name == "."
        || name == ".."
        || name == "node_modules"
    {
        return Err(format!(
            "dsh: invalid profile name {}",
            serde_json::to_string(name).unwrap_or_default()
        ));
    }
    Ok(home.join(PROFILES_DIR).join(name))
}

/// The patch files a bundle declares, as written.
pub fn bundle_patch_files(bundle: &Value) -> Result<Vec<String>, String> {
    match bundle.get("patch") {
        Some(Value::String(file)) => Ok(vec![file.clone()]),
        Some(Value::Array(files)) if files.iter().all(Value::is_string) => Ok(files
            .iter()
            .filter_map(|file| file.as_str().map(str::to_owned))
            .collect()),
        _ => Err("dsh.bundle.patch must be a file path or a list of file paths".into()),
    }
}

/// Resolve a bundle declaration to ordered absolute patch files.
pub fn bundle_patch_paths(package_dir: &Path, bundle: &Value) -> Result<Vec<PathBuf>, String> {
    Ok(bundle_patch_files(bundle)?
        .into_iter()
        .map(|file| package_dir.join(file))
        .collect())
}

/// Initialize a profile directory without touching existing files.
pub fn init_profile(dir: &Path, bundles: &[String]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let manifest_path = dir.join("package.json");
    if !manifest_path.exists() {
        let base = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("profile");
        let manifest = json!({
            "name": format!("dsh-profile-{base}"),
            "private": true,
            "dependencies": {},
            "dsh": {"profile": {"bundles": bundles}},
        });
        fs::write(
            manifest_path,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&manifest).unwrap_or_else(|_| "{}".into())
            ),
        )?;
    }
    let patch_path = dir.join(PROFILE_PATCH_FILENAME);
    if !patch_path.exists() {
        fs::write(patch_path, PROFILE_PATCH_TEMPLATE)?;
    }
    let workspace_path = dir.join("pnpm-workspace.yaml");
    if !workspace_path.exists() {
        fs::write(workspace_path, PROFILE_PNPM_WORKSPACE)?;
    }
    Ok(())
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn real_dir(path: &Path) -> std::io::Result<PathBuf> {
    fs::canonicalize(path)
}

fn symlinks_under(modules: &Path) -> Vec<PathBuf> {
    let mut links = Vec::new();
    let Ok(entries) = fs::read_dir(modules) else {
        return links;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            links.push(path);
        } else if entry.file_name().to_string_lossy().starts_with('@') && file_type.is_dir() {
            if let Ok(children) = fs::read_dir(&path) {
                for child in children.flatten() {
                    if child.file_type().is_ok_and(|kind| kind.is_symlink()) {
                        links.push(child.path());
                    }
                }
            }
        }
    }
    links
}

fn points_into(link: &Path, root: &Path) -> bool {
    let Ok(target) = fs::read_link(link) else {
        return false;
    };
    let target = if target.is_absolute() {
        target
    } else {
        link.parent().unwrap_or_else(|| Path::new(".")).join(target)
    };
    let Some(parent) = target.parent() else {
        return false;
    };
    let Ok(parent) = fs::canonicalize(parent) else {
        return false;
    };
    let Ok(root) = fs::canonicalize(root) else {
        return false;
    };
    parent == root || parent.starts_with(root)
}

/// Remove the package projections the dsh 0.1.5 link backend left in a profile.
pub fn remove_link_projections(dir: &Path) -> std::io::Result<()> {
    let owned = dir.join(LINK_PROJECTION_DIR);
    if !owned.exists() {
        return Ok(());
    }
    let owned_modules = owned.join("node_modules");
    for link in symlinks_under(&dir.join("node_modules")) {
        if points_into(&link, &owned_modules) {
            fs::remove_file(&link)?;
        }
    }
    fs::remove_dir_all(&owned)?;
    Ok(())
}

fn linked_profile_roots(profile: &Profile, profiles_dir: &Path) -> Vec<LinkedRoot> {
    let modules = profile.dir.join("node_modules");
    let links = symlinks_under(&modules);
    if links.is_empty() {
        return Vec::new();
    }
    let tree = fs::canonicalize(profiles_dir).unwrap_or_else(|_| normalize(profiles_dir));
    let profile_tree = fs::canonicalize(&profile.dir).unwrap_or_else(|_| normalize(&profile.dir));
    let mut roots = Vec::new();
    for link in links {
        let Ok(real_path) = real_dir(&link) else {
            continue;
        };
        if real_path.starts_with(&tree)
            || real_path.starts_with(&profile_tree)
            || !real_path.is_dir()
        {
            continue;
        }
        let name = link
            .strip_prefix(&modules)
            .unwrap_or(&link)
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        roots.push(LinkedRoot { name, real_path });
    }
    roots.sort_by(|left, right| left.name.cmp(&right.name));
    roots
}

/// Read a profile manifest with the exact diagnostic shape of the TypeScript reader.
pub fn read_profile_manifest(bin_name: &str, dir: &Path) -> Result<ProfileManifest, String> {
    let path = dir.join("package.json");
    let raw = fs::read_to_string(&path).map_err(|error| {
        format!(
            "{bin_name}: failed to read profile manifest {}: {error}",
            path.display()
        )
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|error| {
        format!(
            "{bin_name}: failed to parse profile manifest {}: {error}",
            path.display()
        )
    })?;
    if !value.is_object() {
        return Err(format!(
            "{bin_name}: profile manifest {} must hold a JSON object",
            path.display()
        ));
    }
    serde_json::from_value(value).map_err(|error| {
        format!(
            "{bin_name}: failed to parse profile manifest {}: {error}",
            path.display()
        )
    })
}

/// Write a profile manifest as 2-space JSON with a trailing newline.
pub fn write_profile_manifest(dir: &Path, manifest: &ProfileManifest) -> std::io::Result<()> {
    fs::write(
        dir.join("package.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(manifest).unwrap_or_else(|_| "{}".into())
        ),
    )
}

fn valid_node_platform(platform: &str) -> bool {
    matches!(
        platform,
        "aix"
            | "android"
            | "darwin"
            | "freebsd"
            | "haiku"
            | "linux"
            | "openbsd"
            | "sunos"
            | "win32"
            | "cygwin"
            | "netbsd"
    )
}

fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|release| release.to_ascii_lowercase().contains("microsoft"))
            .unwrap_or(false)
}

/// Error used when a valid bundle declaration excludes the current Host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedBundlePlatformError {
    pub platforms: Vec<String>,
    pub platform: String,
}

impl std::fmt::Display for UnsupportedBundlePlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Bundle supports Host platforms {}; the DSH Host is running {}",
            self.platforms.join(", "),
            self.platform
        )
    }
}
impl std::error::Error for UnsupportedBundlePlatformError {}

/// Validate optional `dsh.bundle.platforms` host admission metadata.
pub fn assert_bundle_platform(platforms: Option<&Value>, platform: &str) -> Result<(), String> {
    let Some(platforms) = platforms else {
        return Ok(());
    };
    let Some(list) = platforms.as_array() else {
        return Err(
            "dsh.bundle.platforms must be a nonempty list of Node platform names or wsl".into(),
        );
    };
    let names: Vec<String> = list
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    if list.is_empty()
        || names.len() != list.len()
        || names
            .iter()
            .any(|name| name != "wsl" && !valid_node_platform(name))
    {
        return Err(
            "dsh.bundle.platforms must be a nonempty list of Node platform names or wsl".into(),
        );
    }
    if names.iter().any(|name| name == platform)
        || (platform == "linux" && names.iter().any(|n| n == "wsl") && is_wsl())
    {
        return Ok(());
    }
    Err(UnsupportedBundlePlatformError {
        platforms: names,
        platform: platform.to_owned(),
    }
    .to_string())
}

/// Node-like package-directory probe: walk ancestor `node_modules` directories
/// from the anchor's directory and select the first package manifest.
pub fn package_dir_from_anchor(anchor: &Path, package_name: &str) -> Option<PathBuf> {
    let mut dir = if anchor.is_dir() {
        anchor.to_path_buf()
    } else {
        anchor.parent()?.to_path_buf()
    };
    loop {
        let candidate = dir.join("node_modules").join(package_name);
        if candidate.join("package.json").exists() {
            return Some(candidate);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Resolve one bundle package directory: installation anchor first, then profile.
pub fn resolve_bundle_dir(
    bin_name: &str,
    package_name: &str,
    install_anchor: &Path,
    profile_dir: &Path,
) -> Result<PathBuf, String> {
    for anchor in [
        install_anchor.to_path_buf(),
        profile_dir.join("package.json"),
    ] {
        if let Some(dir) = package_dir_from_anchor(&anchor, package_name) {
            return Ok(dir);
        }
    }
    let profile_name = profile_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    Err(format!(
        "{bin_name}: cannot resolve profile bundle {} from the dsh installation or {}; run 'dsh plugin --profile {profile_name} install' if its dependency is not installed",
        serde_json::to_string(package_name).unwrap_or_default(),
        profile_dir.display()
    ))
}

/// Narrow facade for installation-owned profile templates. The official bundle
/// catalog belongs to its own crate; embedders wire its native implementation
/// here rather than app-boot duplicating that cross-lane data.
pub trait ProfileTemplateCatalog: Send + Sync {
    fn template_bundles(&self, profile_name: &str) -> Option<Vec<String>>;
    fn retired_bundles(&self) -> BTreeSet<String> {
        BTreeSet::new()
    }
}

/// Empty catalog used by low-level embedders; named existing profiles load unchanged.
#[derive(Debug, Default)]
pub struct EmptyProfileTemplateCatalog;
impl ProfileTemplateCatalog for EmptyProfileTemplateCatalog {
    fn template_bundles(&self, _profile_name: &str) -> Option<Vec<String>> {
        None
    }
}

/// Load an initialized profile directory. Unreadable, unsupported, and
/// incompatible bundles are skipped with reasons; manifest and user-layer
/// failures remain loud errors.
pub fn load_profile_directory(
    bin_name: &str,
    dir: &Path,
    install_anchor: &Path,
    user_layer: bool,
) -> Result<Profile, String> {
    let manifest = read_profile_manifest(bin_name, dir)?;
    let bundles = manifest.bundles();
    let mut layers = Vec::new();
    let mut skipped_bundles = Vec::new();
    let exemptions = if bundles.is_empty() {
        BTreeMap::new()
    } else {
        read_profile_version_exemptions(dir)
    };
    for package_name in bundles {
        let result = (|| -> Result<ProfileLayer, String> {
            let package_dir = resolve_bundle_dir(bin_name, &package_name, install_anchor, dir)?;
            let bundle_manifest = read_profile_manifest(bin_name, &package_dir)?;
            let Some(bundle) = bundle_manifest.bundle().cloned() else {
                return Err(format!(
                    "{bin_name}: profile bundle {} declares no dsh.bundle in its package.json",
                    serde_json::to_string(&package_name).unwrap_or_default()
                ));
            };
            assert_bundle_platform(
                bundle.get("platforms"),
                super::profile_plugins::node_platform(),
            )?;
            let issue = evaluate_plugin_compatibility(
                &bundle_manifest.to_value(),
                &exemptions,
                env_runtime_version(),
            )?;
            if let Some(issue) = issue.filter(|issue| !issue.exempted) {
                return Err(plugin_compatibility_warning(&issue));
            }
            let patch_paths = bundle_patch_paths(&package_dir, &bundle)?;
            let mut patches = Vec::new();
            for patch_path in &patch_paths {
                patches.extend(load_overlay_patches(bin_name, patch_path)?);
            }
            Ok(ProfileLayer {
                package_name: package_name.clone(),
                package_dir,
                patch_paths,
                patches,
            })
        })();
        match result {
            Ok(layer) => layers.push(layer),
            Err(reason) => skipped_bundles.push(SkippedBundle {
                package_name,
                reason,
            }),
        }
    }
    let patch_path = dir.join(PROFILE_PATCH_FILENAME);
    let patches = if user_layer && patch_path.exists() {
        load_overlay_patches(bin_name, &patch_path)?
    } else {
        Vec::new()
    };
    Ok(Profile {
        name: dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned(),
        dir: dir.to_path_buf(),
        layers,
        patch_path,
        patches,
        skipped_bundles,
    })
}

fn env_runtime_version() -> &'static str {
    // The TypeScript package reads its own package.json. During the migration
    // the crate version is the integration contract point; expose an explicit
    // environment override for release embedders until package metadata is generated.
    "0.0.0"
}

/// Load a named Harness-home profile, initializing a template only when the
/// wired catalog knows one. Missing user-defined profiles fail loud.
pub fn load_profile(
    bin_name: &str,
    name: &str,
    install_anchor: &Path,
    home: &Path,
    user_layer: bool,
    templates: &dyn ProfileTemplateCatalog,
) -> Result<Profile, String> {
    let dir = resolve_profile_dir(name, home)?;
    if !dir.join("package.json").exists() {
        let Some(bundles) = templates.template_bundles(name) else {
            return Err(format!(
                "{bin_name}: profile {} does not exist; create it with 'dsh plugin --profile {name} add <package>'",
                serde_json::to_string(name).unwrap_or_default()
            ));
        };
        init_profile(&dir, &bundles).map_err(|e| e.to_string())?;
    }
    remove_link_projections(&dir).map_err(|e| e.to_string())?;
    load_profile_directory(bin_name, &dir, install_anchor, user_layer)
}

fn read_package_manifest(anchor: &Path) -> Result<ProfileManifest, String> {
    let raw = fs::read_to_string(anchor)
        .map_err(|e| format!("failed to read {}: {e}", anchor.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("failed to parse {}: {e}", anchor.display()))
}

fn dependency_closure(
    anchors: &[PathBuf],
    reserved: &HashSet<String>,
    declarers: Option<&mut HashMap<String, PathBuf>>,
    versions: Option<&mut HashMap<String, Option<String>>>,
) -> Result<HashMap<String, PathBuf>, String> {
    let mut links = HashMap::new();
    let mut visited: HashSet<String> = reserved.clone();
    let mut declarers = declarers;
    let mut versions = versions;
    for anchor in anchors {
        let canonical_dir = fs::canonicalize(anchor.parent().unwrap_or_else(|| Path::new(".")))
            .unwrap_or_else(|_| {
                anchor
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf()
            });
        let canonical_anchor = canonical_dir.join(anchor.file_name().unwrap_or_default());
        let manifest = read_package_manifest(&canonical_anchor)?;
        if let Some(name) = &manifest.name {
            if visited.insert(name.clone()) {
                links.insert(name.clone(), canonical_dir.clone());
                if let Some(declarers) = declarers.as_deref_mut() {
                    declarers.insert(name.clone(), canonical_anchor.clone());
                }
                if let Some(versions) = versions.as_deref_mut() {
                    versions.insert(name.clone(), manifest.version.clone());
                }
            }
        }
        let mut queue = VecDeque::from([(canonical_anchor.clone(), manifest)]);
        while let Some((next_anchor, next_manifest)) = queue.pop_front() {
            for dep in next_manifest.dependency_names() {
                if visited.contains(&dep) {
                    continue;
                }
                let Some(dir) = package_dir_from_anchor(&next_anchor, &dep) else {
                    continue;
                };
                visited.insert(dep.clone());
                links.insert(dep.clone(), dir.clone());
                if let Some(declarers) = declarers.as_deref_mut() {
                    declarers.insert(dep.clone(), next_anchor.clone());
                }
                let manifest_path = fs::canonicalize(&dir).unwrap_or(dir).join("package.json");
                let dependency_manifest = read_package_manifest(&manifest_path)?;
                if let Some(versions) = versions.as_deref_mut() {
                    versions.insert(dep.clone(), dependency_manifest.version.clone());
                }
                queue.push_back((manifest_path, dependency_manifest));
            }
        }
    }
    Ok(links)
}

/// Compute the immutable runtime package table without writing module-resolution files.
pub fn create_runtime_resolution(
    install_anchor: &Path,
    profile: Option<&Profile>,
    home: &Path,
) -> Result<RuntimeResolution, String> {
    let profiles_dir = home.join(PROFILES_DIR);
    let skipped: HashSet<String> = profile
        .map(|p| {
            p.skipped_bundles
                .iter()
                .map(|s| s.package_name.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut declarers = HashMap::new();
    let mut versions = HashMap::new();
    let installation = dependency_closure(
        &[install_anchor.to_path_buf()],
        &skipped,
        Some(&mut declarers),
        Some(&mut versions),
    )?;
    let installation_names: HashSet<String> = installation.keys().cloned().collect();
    let mut profile_declarers = HashMap::new();
    let mut profile_versions = HashMap::new();
    let profile_packages = if let Some(profile) = profile {
        let anchors: Vec<PathBuf> = profile
            .layers
            .iter()
            .filter(|layer| !installation_names.contains(&layer.package_name))
            .map(|layer| layer.package_dir.join("package.json"))
            .collect();
        let mut links = dependency_closure(
            &anchors,
            &installation_names,
            Some(&mut profile_declarers),
            Some(&mut profile_versions),
        )?;
        for layer in &profile.layers {
            links.remove(&layer.package_name);
        }
        links
    } else {
        HashMap::new()
    };
    let local_package_names = profile
        .and_then(|profile| read_profile_manifest("dsh", &profile.dir).ok())
        .map(|manifest| {
            manifest
                .dependency_names()
                .into_iter()
                .filter(|name| {
                    profile
                        .map(|p| {
                            p.dir
                                .join("node_modules")
                                .join(name)
                                .join("package.json")
                                .exists()
                        })
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    let entries = installation
        .iter()
        .map(|(name, package_dir)| RuntimeResolutionEntry {
            name: name.clone(),
            package_dir: package_dir.clone(),
            version: versions.get(name).cloned().flatten(),
            declarer: declarers
                .get(name)
                .cloned()
                .unwrap_or_else(|| install_anchor.to_path_buf()),
            scope: RuntimeResolutionScope::Installation,
        })
        .chain(profile_packages.iter().map(|(name, package_dir)| {
            RuntimeResolutionEntry {
                name: name.clone(),
                package_dir: package_dir.clone(),
                version: profile_versions.get(name).cloned().flatten(),
                declarer: profile_declarers
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| install_anchor.to_path_buf()),
                scope: RuntimeResolutionScope::Profile,
            }
        }))
        .collect();
    Ok(RuntimeResolution {
        profiles_dir: profiles_dir.clone(),
        profile_dir: profile.map(|p| p.dir.clone()),
        local_package_names,
        entries,
        linked_roots: profile
            .map(|p| linked_profile_roots(p, &profiles_dir))
            .unwrap_or_default(),
    })
}

/// Back up the profile patch and retain only the caller's recovery bundles.
/// The caller owns shutdown and write exclusion. Returns the timestamped backup
/// path, or `None` when no patch existed.
pub fn sanitize_profile(
    bin_name: &str,
    profile_dir: &Path,
    bundles: &[String],
) -> Result<Option<PathBuf>, String> {
    let manifest_path = profile_dir.join("package.json");
    let manifest = if manifest_path.exists() {
        Some(read_profile_manifest(bin_name, profile_dir)?)
    } else {
        None
    };
    let patch_path = profile_dir.join(PROFILE_PATCH_FILENAME);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let backup_base = format!("{}.bak-{millis}", patch_path.display());
    let mut backup_path = PathBuf::from(&backup_base);
    let mut ordinal = 0;
    while backup_path.exists() {
        ordinal += 1;
        backup_path = PathBuf::from(format!("{backup_base}-{ordinal}"));
    }
    let backup = match fs::rename(&patch_path, &backup_path) {
        Ok(()) => Some(backup_path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    if let Some(manifest) = manifest {
        let updated = manifest.with_bundles(bundles);
        write_profile_manifest(profile_dir, &updated).map_err(|e| e.to_string())?;
    }
    Ok(backup)
}

/// Parse a patch file as a profile layer convenience used by hosts that do not
/// need the optional/required distinction.
pub fn read_patch_file(bin_name: &str, path: &Path) -> Result<Vec<Value>, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("{bin_name}: failed to read patches {}: {e}", path.display()))?;
    parse_patch_list(bin_name, path, &content, "patches")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names_are_single_path_components() {
        assert!(resolve_profile_dir("default", Path::new("/h")).is_ok());
        assert!(resolve_profile_dir("node_modules", Path::new("/h")).is_err());
        assert!(resolve_profile_dir("a/b", Path::new("/h")).is_err());
        assert!(resolve_profile_dir("", Path::new("/h")).is_err());
    }

    #[test]
    fn bundle_patch_declaration_is_strict() {
        assert_eq!(
            bundle_patch_files(&json!({"patch":"x.yml"})).unwrap(),
            ["x.yml"]
        );
        assert_eq!(
            bundle_patch_files(&json!({"patch":["a","b"]})).unwrap(),
            ["a", "b"]
        );
        assert!(bundle_patch_files(&json!({"patch":[]})).unwrap().is_empty());
        assert!(bundle_patch_files(&json!({"patch":1})).is_err());
    }

    #[test]
    fn platform_validation_accepts_wsl_only_on_linux_wsl() {
        assert!(assert_bundle_platform(Some(&json!(["darwin"])), "darwin").is_ok());
        assert!(assert_bundle_platform(Some(&json!([])), "darwin").is_err());
        assert!(assert_bundle_platform(Some(&json!(["plan9"])), "darwin").is_err());
        assert!(assert_bundle_platform(Some(&json!(["linux"])), "darwin").is_err());
    }

    #[test]
    fn manifest_bundle_update_preserves_other_fields() {
        let manifest = ProfileManifest {
            name: Some("x".into()),
            dsh: Some(json!({"profile":{"bundles":["a"],"other":true},"other":1})),
            ..Default::default()
        };
        let updated = manifest.with_bundles(&["b".into()]);
        assert_eq!(updated.bundles(), ["b"]);
        assert_eq!(updated.dsh.as_ref().unwrap()["profile"]["other"], true);
        assert_eq!(updated.dsh.as_ref().unwrap()["other"], 1);
    }
}
