//! Migration unit `u089a`: Typert package artifact discovery, resolution, caching, and manifest validation.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use dsh_typert_protocol::units::u089b::*;

pub const TYPERT_HOST_EXPORT: &str = "./typert";
pub const TYPERT_LOADER_PLUGIN_NAME: &str = "typert-loader";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TypertLoaderConfig {
    #[serde(default)]
    pub packages: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypertPackageIdentity {
    pub name: String,
    pub version: Option<String>,
    pub root: PathBuf,
    pub artifact: PathBuf,
}

/// Immutable loaded artifact held for the lifetime of this process cache.
#[derive(Clone, Debug)]
pub struct TypertArtifact {
    pub identity: TypertPackageIdentity,
    pub manifest: TypertManifest,
}

#[derive(Clone, Debug)]
struct CachedArtifact {
    artifact: Arc<TypertArtifact>,
    artifact_mtime: Option<std::time::SystemTime>,
}

#[derive(Default)]
struct LoaderState {
    artifacts: HashMap<PathBuf, CachedArtifact>,
    scanned: HashMap<PathBuf, HashSet<String>>,
}

/// Process artifact cache. Entries never expire; scans are incremental per entry name.
#[derive(Default)]
pub struct TypertLoader {
    state: RwLock<LoaderState>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PackageJson {
    name: Option<String>,
    version: Option<String>,
    exports: Option<Value>,
}

fn load_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("typert-loader: cannot read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("typert-loader: invalid JSON in {}: {error}", path.display()))
}

fn package_json(root: &Path) -> Result<PackageJson, String> {
    serde_json::from_value(load_json(&root.join("package.json"))?).map_err(|error| {
        format!(
            "typert-loader: invalid package.json in {}: {error}",
            root.display()
        )
    })
}

fn artifact_export_target(package: &PackageJson, pkg_name: &str) -> Result<String, String> {
    let Some(exports) = &package.exports else {
        return Err(format!(
            "typert-loader: {pkg_name} does not declare exports"
        ));
    };
    let Some(target) = exports.get(TYPERT_HOST_EXPORT) else {
        return Err(format!(
            "typert-loader: {pkg_name} does not export \"{TYPERT_HOST_EXPORT}\""
        ));
    };
    match target {
        Value::String(value) if !value.is_empty() => Ok(value.clone()),
        Value::Object(object) => match object.get("default") {
            Some(Value::String(value)) if !value.is_empty() => Ok(value.clone()),
            _ => Err(format!(
                "typert-loader: {pkg_name} exports[\"{TYPERT_HOST_EXPORT}\"] must be a string or an object with a string default"
            )),
        },
        _ => Err(format!(
            "typert-loader: {pkg_name} exports[\"{TYPERT_HOST_EXPORT}\"] must be a string or an object with a string default"
        )),
    }
}

fn resolve_relative(root: &Path, specifier: &str) -> Result<PathBuf, String> {
    if !specifier.starts_with("./") {
        return Err(format!(
            "typert-loader: Typert artifact target \"{specifier}\" must be package-relative"
        ));
    }
    let path = root.join(&specifier[2..]);
    if !path.is_file() {
        return Err(format!(
            "typert-loader: Typert artifact {} does not exist",
            path.display()
        ));
    }
    Ok(path)
}

/// Validate manifest behavior beyond compiler-independent structural validation.
pub fn validate_typert_manifest(manifest: &TypertManifest) -> Result<(), String> {
    validate_manifest(manifest)?;
    for invocation in &manifest.invocations {
        if invocation.service.trim().is_empty() {
            return Err(format!(
                "typert-loader: invocation \"{}\" service is empty",
                invocation.id
            ));
        }
        if let Some(source) = &invocation.source_location {
            if source.file.trim().is_empty() {
                return Err(format!(
                    "typert-loader: invocation \"{}\" sourceLocation file is empty",
                    invocation.id
                ));
            }
        }
    }
    Ok(())
}

impl TypertLoader {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Resolve one explicit package root. Broken explicit packages fail loudly.
    pub fn load_package(
        self: &Arc<Self>,
        root: impl AsRef<Path>,
    ) -> Result<Arc<TypertArtifact>, String> {
        let root = root.as_ref().canonicalize().map_err(|error| {
            format!(
                "typert-loader: cannot resolve {}: {error}",
                root.as_ref().display()
            )
        })?;
        if let Some(cached) = self
            .state
            .read()
            .expect("typert loader poisoned")
            .artifacts
            .get(&root)
        {
            return Ok(cached.artifact.clone());
        }
        let package = package_json(&root)?;
        let name = package
            .name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "typert-loader: {} package.json must declare a non-empty name",
                    root.display()
                )
            })?;
        let target = artifact_export_target(&package, &name)?;
        let artifact_path = resolve_relative(&root, &target)?;
        let manifest: TypertManifest =
            serde_json::from_value(load_json(&artifact_path)?).map_err(|error| {
                format!(
                    "typert-loader: invalid Typert manifest {}: {error}",
                    artifact_path.display()
                )
            })?;
        if manifest.package != name {
            return Err(format!(
                "typert-loader: Typert manifest package \"{}\" does not match package \"{name}\"",
                manifest.package
            ));
        }
        validate_typert_manifest(&manifest)?;
        let artifact = Arc::new(TypertArtifact {
            identity: TypertPackageIdentity {
                name,
                version: package.version.filter(|version| !version.trim().is_empty()),
                root: root.clone(),
                artifact: artifact_path.clone(),
            },
            manifest,
        });
        let mtime = fs::metadata(&artifact_path)
            .and_then(|metadata| metadata.modified())
            .ok();
        self.state
            .write()
            .expect("typert loader poisoned")
            .artifacts
            .insert(
                root,
                CachedArtifact {
                    artifact: artifact.clone(),
                    artifact_mtime: mtime,
                },
            );
        Ok(artifact)
    }

    /// Scan dependency package directories once per entry name and return successful artifacts.
    /// Explicitly listed broken packages fail; directory scan ignores non-package entries exactly
    /// as package-manager scanning does.
    pub fn scan_roots(
        self: &Arc<Self>,
        roots: &[PathBuf],
    ) -> Result<Vec<Arc<TypertArtifact>>, String> {
        let mut out = BTreeMap::<String, Arc<TypertArtifact>>::new();
        for root in roots {
            let entries = fs::read_dir(root).map_err(|error| {
                format!("typert-loader: cannot scan {}: {error}", root.display())
            })?;
            for entry in entries {
                let entry = entry.map_err(|error| {
                    format!("typert-loader: cannot scan {}: {error}", root.display())
                })?;
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let mut state = self.state.write().expect("typert loader poisoned");
                let scanned = state.scanned.entry(root.clone()).or_default();
                if !scanned.insert(name) {
                    continue;
                }
                drop(state);
                let package_root = entry.path();
                if !package_root.join("package.json").is_file() {
                    continue;
                }
                if let Ok(artifact) = self.load_package(&package_root) {
                    out.insert(artifact.identity.name.clone(), artifact);
                }
            }
        }
        Ok(out.into_values().collect())
    }

    pub fn cache_len(&self) -> usize {
        self.state
            .read()
            .expect("typert loader poisoned")
            .artifacts
            .len()
    }
}

/// Resolve configured packages in declaration order; duplicates reuse the immutable cache.
pub fn resolve_configured_packages(
    loader: &Arc<TypertLoader>,
    config: &TypertLoaderConfig,
    base: &Path,
) -> Result<Vec<Arc<TypertArtifact>>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for package in &config.packages {
        if package.trim().is_empty() {
            return Err("typert-loader: configured package names must be non-empty strings".into());
        }
        if !seen.insert(package.clone()) {
            continue;
        }
        let root = if Path::new(package).is_absolute() {
            PathBuf::from(package)
        } else {
            base.join(package)
        };
        out.push(loader.load_package(root)?);
    }
    Ok(out)
}
