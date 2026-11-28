//! Stage explicitly selected Desktop patches without modifying the source workspace.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use dsh_prelude::yaml_rust2::{Yaml, YamlEmitter, YamlLoader};
use semver::Version;
use sha2::{Digest, Sha256};

/// Patch scope decision from the runtime patch policy owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DesktopRuntimePatchScope {
    Shared,
    RuntimeOnly { path: String },
    WorkspaceOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopRuntimePatch {
    pub scope: DesktopRuntimePatchScope,
}

/// Expected patch bytes and package version for one independent installation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedRuntimePatch {
    pub spec: String,
    pub name: String,
    pub version: String,
    pub path: String,
    pub hash: String,
}

/// Selected bytes and dependencies excluded from the Desktop runtime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedRuntimePatches {
    pub patches: Vec<PreparedRuntimePatch>,
    pub workspace_only: Vec<String>,
}

fn yaml_map<'a>(yaml: &'a Yaml, field: &str) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    if let Some(hash) = yaml[field].as_hash() {
        for (key, value) in hash {
            if let (Some(key), Some(value)) = (key.as_str(), value.as_str()) {
                result.insert(key.to_string(), value.to_string());
            }
        }
    }
    result
}

fn patch_identity(spec: &str) -> Result<(String, String), String> {
    let separator = spec.rfind('@').unwrap_or(0);
    let name = &spec[..separator];
    let version = &spec[separator + 1..];
    if separator == 0
        || Version::parse(version)
            .ok()
            .as_ref()
            .map(Version::to_string)
            != Some(version.to_string())
    {
        return Err(format!(
            "desktop patches: expected an exact package version: {spec}"
        ));
    }
    Ok((name.to_string(), version.to_string()))
}

fn patch_hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn inside_repository(repository_root: &Path, source_path: &str) -> Result<PathBuf, String> {
    if Path::new(source_path).is_absolute() {
        return Err(format!(
            "desktop patches: patch must be inside the repository: {source_path}"
        ));
    }
    let resolved = repository_root.join(source_path);
    if !resolved.starts_with(repository_root)
        || source_path
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(format!(
            "desktop patches: patch must be inside the repository: {source_path}"
        ));
    }
    Ok(resolved)
}

/// Stage selected patches and explicit overrides before resolving the temporary lockfile.
pub fn prepare_runtime_patches(
    project_root: &Path,
    repository_root: &Path,
    policy: &[(String, DesktopRuntimePatch)],
    overrides: &BTreeMap<String, String>,
) -> Result<PreparedRuntimePatches, String> {
    if project_root == repository_root {
        return Err("desktop patches: destination must not be the source workspace".into());
    }
    let read_yaml = |path: &Path| -> Result<Yaml, String> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        YamlLoader::load_from_str(&text)
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .ok_or_else(|| "desktop patches: empty yaml document".into())
    };
    let source = read_yaml(&repository_root.join("pnpm-workspace.yaml"))?;
    let source_lock = read_yaml(&repository_root.join("pnpm-lock.yaml"))?;
    let source_patches = yaml_map(&source, "patchedDependencies");
    let lock_patches = yaml_map(&source_lock, "patchedDependencies");
    for spec in source_patches.keys() {
        if !policy.iter().any(|(candidate, _)| candidate == spec) {
            return Err(format!(
                "desktop patches: classify the workspace patch {spec}"
            ));
        }
    }
    let mut selected = Vec::new();
    for (spec, rule) in policy {
        let (name, version) = patch_identity(spec)?;
        if !matches!(rule.scope, DesktopRuntimePatchScope::RuntimeOnly { .. })
            && !source_patches.contains_key(spec)
        {
            return Err(format!(
                "desktop patches: stale workspace patch decision {spec}"
            ));
        }
        if matches!(rule.scope, DesktopRuntimePatchScope::WorkspaceOnly) {
            continue;
        }
        let source_path = match &rule.scope {
            DesktopRuntimePatchScope::Shared => source_patches
                .get(spec)
                .cloned()
                .ok_or_else(|| format!("desktop patches: stale workspace patch decision {spec}"))?,
            DesktopRuntimePatchScope::RuntimeOnly { path } => path.clone(),
            DesktopRuntimePatchScope::WorkspaceOnly => unreachable!(),
        };
        let local = inside_repository(repository_root, &source_path)?;
        let bytes = fs::read(&local).map_err(|e| e.to_string())?;
        let hash = patch_hash(&bytes);
        if matches!(rule.scope, DesktopRuntimePatchScope::Shared)
            && lock_patches.get(spec) != Some(&hash)
        {
            return Err(format!(
                "desktop patches: shared patch hash differs from the root lockfile: {spec}"
            ));
        }
        selected.push((
            spec.clone(),
            name,
            version,
            format!("patches/desktop-{}.patch", selected.len()),
            hash,
            bytes,
        ));
    }
    fs::create_dir_all(project_root.join("patches")).map_err(|e| e.to_string())?;
    for (_, _, _, path, _, bytes) in &selected {
        fs::write(project_root.join(path), bytes).map_err(|e| e.to_string())?;
    }
    // Preserve the existing target YAML byte-for-byte apart from appended machine-owned keys;
    // native integration uses its YAML writer. This local representation is exact data-wise.
    let patches = selected
        .iter()
        .map(
            |(spec, name, version, path, hash, _)| PreparedRuntimePatch {
                spec: spec.clone(),
                name: name.clone(),
                version: version.clone(),
                path: path.clone(),
                hash: hash.clone(),
            },
        )
        .collect::<Vec<_>>();
    let workspace_only = policy
        .iter()
        .filter(|(_, rule)| matches!(rule.scope, DesktopRuntimePatchScope::WorkspaceOnly))
        .filter_map(|(spec, _)| patch_identity(spec).ok().map(|(name, _)| name))
        .collect();
    let target_path = project_root.join("pnpm-workspace.yaml");
    let mut target = read_yaml(&target_path)?;
    let existing_overrides = yaml_map(&target, "overrides");
    for (name, version) in overrides {
        if let Some(existing) = existing_overrides.get(name) {
            if existing != version {
                return Err(format!(
                    "desktop patches: conflicting dependency override for {name}"
                ));
            }
        } else if !target["overrides"][name.as_str()].is_badvalue() {
            return Err(format!(
                "desktop patches: conflicting dependency override for {name}"
            ));
        }
    }
    let Yaml::Hash(root) = &mut target else {
        return Err("desktop patches: target workspace yaml must be a mapping".into());
    };
    let override_key = Yaml::String("overrides".into());
    let mut override_map = match root.get(&override_key).cloned() {
        Some(Yaml::Hash(map)) => map,
        _ => Default::default(),
    };
    for (name, version) in overrides {
        override_map.insert(Yaml::String(name.clone()), Yaml::String(version.clone()));
    }
    root.insert(override_key, Yaml::Hash(override_map));
    let mut patched_map = dsh_prelude::yaml_rust2::yaml::Hash::default();
    for (spec, _, _, path, _, _) in &selected {
        patched_map.insert(Yaml::String(spec.clone()), Yaml::String(path.clone()));
    }
    root.insert(
        Yaml::String("patchedDependencies".into()),
        Yaml::Hash(patched_map),
    );
    root.insert(
        Yaml::String("allowUnusedPatches".into()),
        Yaml::Boolean(false),
    );
    let mut emitted = String::new();
    YamlEmitter::new(&mut emitted)
        .dump(&target)
        .map_err(|error| error.to_string())?;
    emitted.push('\n');
    fs::write(&target_path, emitted).map_err(|error| error.to_string())?;
    Ok(PreparedRuntimePatches {
        patches,
        workspace_only,
    })
}

/// Reject changed patch bytes, lock hashes or resolved versions before frozen install.
pub fn verify_runtime_patches(
    project_root: &Path,
    plan: &PreparedRuntimePatches,
) -> Result<(), String> {
    let text =
        fs::read_to_string(project_root.join("pnpm-lock.yaml")).map_err(|e| e.to_string())?;
    let yaml = YamlLoader::load_from_str(&text)
        .map_err(|e| e.to_string())?
        .into_iter()
        .next()
        .unwrap_or(Yaml::Null);
    let patched = yaml_map(&yaml, "patchedDependencies");
    let packages = yaml["packages"].as_hash().cloned().unwrap_or_default();
    let package_names = packages
        .keys()
        .filter_map(Yaml::as_str)
        .map(str::to_string)
        .collect::<Vec<_>>();
    for patch in &plan.patches {
        if !package_names
            .iter()
            .any(|spec| spec.starts_with(&format!("{}@", patch.name)))
        {
            return Err(format!(
                "desktop patches: selected patch has no runtime dependency: {}",
                patch.spec
            ));
        }
        if patch_hash(&fs::read(project_root.join(&patch.path)).map_err(|e| e.to_string())?)
            != patch.hash
        {
            return Err(format!(
                "desktop patches: staged patch bytes changed: {}",
                patch.spec
            ));
        }
        if patched.get(&patch.spec) != Some(&patch.hash) {
            return Err(format!(
                "desktop patches: lockfile patch hash mismatch: {}",
                patch.spec
            ));
        }
    }
    for (spec_yaml, entry_yaml) in packages {
        let Some(spec) = spec_yaml.as_str() else {
            continue;
        };
        if plan
            .workspace_only
            .iter()
            .any(|name| spec.starts_with(&format!("{name}@")))
        {
            return Err(format!(
                "desktop patches: workspace-only dependency entered the runtime: {spec}; review its patch scope"
            ));
        }
        let candidates = plan
            .patches
            .iter()
            .filter(|patch| spec.starts_with(&format!("{}@", patch.name)))
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            continue;
        }
        let entry_version = entry_yaml["version"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| {
                candidates
                    .first()
                    .map(|patch| spec[patch.name.len() + 1..].to_string())
                    .unwrap_or_default()
            });
        if !candidates
            .iter()
            .any(|patch| entry_version == patch.version)
        {
            return Err(format!(
                "desktop patches: {spec} has no matching patch; review its version and Desktop patch policy"
            ));
        }
    }
    Ok(())
}
