//! Rust port of `apps/desktop/scripts/development-project.ts`: prepare the disposable
//! npm-project view used by an unpackaged shell.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::types::{
    DESKTOP_HOST_PACKAGE, DESKTOP_RUNTIME_FILE, DSH_PACKAGE, DesktopRelease, DesktopTargetPlatform,
};

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct PackageManifest {
    pub name: Option<String>,
    pub version: Option<String>,
    pub dependencies: Option<BTreeMap<String, String>>,
}

/// Inputs whose locations differ between the launcher and isolated tests.
pub struct DevelopmentProjectOptions {
    /// Directory replaced with the generated development project.
    pub project_dir: PathBuf,
    /// Current workspace's `apps/cli` package directory.
    pub cli_dir: PathBuf,
    /// Current workspace's private Desktop Host application directory.
    pub host_dir: PathBuf,
    /// pnpm's workspace-wide virtual-hoist directory.
    pub dependency_dir: PathBuf,
    /// Release identity written into the disposable project metadata.
    pub release: DesktopRelease,
    /// Build target whose prepared payload the disposable project runs against.
    pub target: DesktopTargetPlatform,
}

fn read_manifest(path: &Path) -> Result<PackageManifest, String> {
    let contents = fs::read_to_string(path).map_err(|error| {
        format!(
            "desktop development: cannot read {}: {error}",
            path.display()
        )
    })?;
    serde_json::from_str(&contents).map_err(|error| {
        format!(
            "desktop development: invalid manifest {}: {error}",
            path.display()
        )
    })
}

fn remove_owned_path(path: &Path) -> Result<(), String> {
    let stat = match fs::symlink_metadata(path) {
        Ok(stat) => stat,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let result = if stat.file_type().is_symlink() || stat.is_file() {
        fs::remove_file(path)
    } else {
        fs::remove_dir_all(path)
    };
    result.map_err(|error| {
        format!(
            "desktop development: cannot remove {}: {error}",
            path.display()
        )
    })
}

fn link_directory(source: &Path, destination: &Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let real = source.canonicalize().map_err(|error| {
        format!(
            "desktop development: cannot resolve {}: {error}",
            source.display()
        )
    })?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&real, destination).map_err(|error| {
            format!(
                "desktop development: cannot link {}: {error}",
                destination.display()
            )
        })
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(&real, destination).map_err(|error| {
            format!(
                "desktop development: cannot link {}: {error}",
                destination.display()
            )
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = real;
        Err("desktop development: directory links are unsupported on this platform".to_string())
    }
}

fn mirror_dependency_links(
    source_root: &Path,
    destination_root: &Path,
) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let entries = fs::read_dir(source_root).map_err(|error| error.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let entry_name = entry.file_name().to_string_lossy().to_string();
        if entry_name == ".bin" {
            continue;
        }
        let source = source_root.join(&entry_name);
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        let is_linkable = file_type.is_dir() || file_type.is_symlink();
        if entry_name.starts_with('@') && is_linkable {
            fs::create_dir_all(destination_root.join(&entry_name))
                .map_err(|error| error.to_string())?;
            for scoped in fs::read_dir(&source).map_err(|error| error.to_string())? {
                let scoped = scoped.map_err(|error| error.to_string())?;
                let scoped_type = scoped.file_type().map_err(|error| error.to_string())?;
                if !scoped_type.is_dir() && !scoped_type.is_symlink() {
                    continue;
                }
                let scoped_name = scoped.file_name().to_string_lossy().to_string();
                link_directory(
                    &source.join(&scoped_name),
                    &destination_root.join(&entry_name).join(&scoped_name),
                )?;
                names.push(format!("{entry_name}/{scoped_name}"));
            }
            continue;
        }
        if is_linkable {
            link_directory(&source, &destination_root.join(&entry_name))?;
            names.push(entry_name);
        }
    }
    Ok(names)
}

/// Configured workspace plugins must resolve from the profile even when pnpm does not hoist them.
fn mirror_workspace_dependencies(
    roots: &[&Path],
    destination_root: &Path,
) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let mut visited: Vec<PathBuf> = Vec::new();
    fn visit(
        directory: &Path,
        destination_root: &Path,
        names: &mut Vec<String>,
        visited: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        let source = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if visited.contains(&source) {
            return Ok(());
        }
        visited.push(source.clone());
        let manifest = read_manifest(&source.join("package.json"))?;
        for (name, specifier) in manifest.dependencies.unwrap_or_default() {
            if !specifier.starts_with("workspace:") {
                continue;
            }
            let dependency = name
                .split('/')
                .fold(source.join("node_modules"), |path, part| path.join(part));
            if !dependency.exists() {
                return Err(format!(
                    "desktop development: {name} is missing from {}; run pnpm install",
                    source.display()
                ));
            }
            let destination = name
                .split('/')
                .fold(destination_root.to_path_buf(), |path, part| path.join(part));
            remove_owned_path(&destination)?;
            link_directory(&dependency, &destination)?;
            names.push(name.clone());
            visit(&dependency, destination_root, names, visited)?;
        }
        Ok(())
    }
    for directory in roots {
        visit(directory, destination_root, &mut names, &mut visited)?;
    }
    Ok(names)
}

/// Write the disposable project metadata exactly as `createDevelopmentProjectMetadata`
/// does in the oracle's project-manager module (owned by another migration unit).
pub fn create_development_project_metadata(
    project_dir: &Path,
    release: &DesktopRelease,
    bundles: &[String],
) -> Result<(), String> {
    fs::create_dir_all(project_dir).map_err(|error| error.to_string())?;
    let manifest = serde_json::json!({
        "name": "@deepseek-ai/dsh-desktop-runtime",
        "private": true,
        "version": "0.0.0",
        "dependencies": {
            DSH_PACKAGE: release.version,
            DESKTOP_HOST_PACKAGE: release.version,
        },
        "dsh": { "profile": { "bundles": bundles } },
    });
    write_private_json(&project_dir.join("package.json"), &manifest)?;
    let workspace = "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n";
    write_private(
        &project_dir.join("pnpm-workspace.yaml"),
        workspace.as_bytes(),
    )
}

fn write_private(path: &Path, contents: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| error.to_string())?;
    file.write_all(contents)
        .map_err(|error| error.to_string())?;
    file.flush().map_err(|error| error.to_string())
}

fn write_private_json(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    write_private(
        path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(value).unwrap_or_default()
        )
        .as_bytes(),
    )
}

/// Replace one disposable project with links to the current built workspace.
/// `bundles` supplies the web profile bundle list, which lives in a package owned by
/// another migration unit.
pub fn prepare_development_project(
    options: &DevelopmentProjectOptions,
    bundles: &[String],
) -> Result<PathBuf, String> {
    let cli_manifest = read_manifest(&options.cli_dir.join("package.json"))?;
    if cli_manifest.name.as_deref() != Some(DSH_PACKAGE)
        || cli_manifest.version.as_deref() != Some(options.release.version.as_str())
    {
        return Err(format!(
            "desktop development: apps/cli must be {}@{}, found {:?}@{:?}",
            DSH_PACKAGE, options.release.version, cli_manifest.name, cli_manifest.version
        ));
    }
    if !options.dependency_dir.exists() {
        return Err(
            "desktop development: workspace dependency links are missing; run pnpm install"
                .to_string(),
        );
    }
    let host_manifest = read_manifest(&options.host_dir.join("package.json"))?;
    if host_manifest.name.as_deref() != Some(DESKTOP_HOST_PACKAGE)
        || host_manifest.version.as_deref() != Some(options.release.version.as_str())
    {
        return Err(format!(
            "desktop development: apps/desktop-host must be {}@{}, found {:?}@{:?}",
            DESKTOP_HOST_PACKAGE,
            options.release.version,
            host_manifest.name,
            host_manifest.version
        ));
    }
    if !options.host_dir.join("lib").join("index.js").exists() {
        return Err(
            "desktop development: apps/desktop-host/lib/index.js is missing; run pnpm run build"
                .to_string(),
        );
    }

    remove_owned_path(&options.project_dir)?;
    create_development_project_metadata(&options.project_dir, &options.release, bundles)?;
    let destination_modules = options.project_dir.join("node_modules");
    fs::create_dir_all(&destination_modules).map_err(|error| error.to_string())?;
    let mut names = mirror_dependency_links(&options.dependency_dir, &destination_modules)?;
    names.extend(mirror_workspace_dependencies(
        &[&options.cli_dir, &options.host_dir],
        &destination_modules,
    )?);
    let dsh_link = destination_modules.join("@deepseek-ai").join("dsh");
    remove_owned_path(&dsh_link)?;
    link_directory(&options.cli_dir, &dsh_link)?;
    let host_link = destination_modules
        .join("@deepseek-ai")
        .join("dsh-desktop-host");
    remove_owned_path(&host_link)?;
    link_directory(&options.host_dir, &host_link)?;

    let mut all_names: Vec<String> = names;
    all_names.push(DSH_PACKAGE.to_string());
    all_names.push(DESKTOP_HOST_PACKAGE.to_string());
    all_names.sort();
    all_names.dedup();
    let mut shared_packages = Vec::new();
    for name in &all_names {
        let manifest_path = name
            .split('/')
            .fold(destination_modules.clone(), |path, part| path.join(part))
            .join("package.json");
        if let Ok(manifest) = read_manifest(&manifest_path) {
            if let Some(version) = manifest.version {
                shared_packages.push(serde_json::json!({
                    "name": name,
                    "version": version,
                    "path": format!("node_modules/{name}"),
                }));
            }
        }
    }
    let runtime = serde_json::json!({
        "schemaVersion": 1,
        "release": &options.release,
        "platform": options.target.platform,
        "arch": options.target.arch,
        "sharedPackages": shared_packages,
        "files": [],
    });
    write_private_json(&options.project_dir.join(DESKTOP_RUNTIME_FILE), &runtime)?;
    Ok(options.project_dir.clone())
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_owned_path_ignores_missing_entries() {
        remove_owned_path(Path::new("/nonexistent-dsh-test-path")).unwrap();
    }
}
