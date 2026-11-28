//! Rust port of `apps/desktop/scripts/prepare-package-set.ts`: select and copy the local
//! npm tarball closures that supply Desktop dsh and its private Host.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{
    hash::sha512_base64,
    types::{
        DESKTOP_HOST_PACKAGE, DESKTOP_HOST_RUNTIME_FILES, DESKTOP_PACKAGE_SET_FILE,
        DESKTOP_PACKAGES_DIR, DSH_PACKAGE, DesktopCorePackageRecord, DesktopTargetPlatform,
        parse_desktop_core_package_set,
    },
};

pub const ROOT_PACKAGES: [&str; 2] = [DSH_PACKAGE, DESKTOP_HOST_PACKAGE];

const REQUIRED_DEPENDENCY_SECTIONS: [&str; 2] = ["dependencies", "peerDependencies"];
const OPTIONAL_DEPENDENCY_SECTION: &str = "optionalDependencies";

/// Packed package information needed to form the local Desktop closure.
#[derive(Clone, Debug)]
pub struct PackedDesktopPackage {
    pub tarball: PathBuf,
    pub manifest: serde_json::Value,
}

fn supports_target(
    manifest: &serde_json::Value,
    field: &str,
    target: &str,
) -> Result<bool, String> {
    let Some(values) = manifest.get(field) else {
        return Ok(true);
    };
    let name = manifest
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let array = values
        .as_array()
        .ok_or_else(|| format!("desktop package set: {name} has invalid {field}"))?;
    let mut strings = Vec::new();
    for value in array {
        match value.as_str() {
            Some(value) => strings.push(value.to_string()),
            None => return Err(format!("desktop package set: {name} has invalid {field}")),
        }
    }
    if strings.iter().any(|value| value == &format!("!{target}")) {
        return Ok(false);
    }
    Ok(strings.is_empty()
        || (strings.len() == 1 && strings[0] == "any")
        || strings.iter().any(|value| value == target)
        || strings.iter().all(|value| value.starts_with('!')))
}

fn dependency_names(manifest: &serde_json::Value, section: &str) -> Result<Vec<String>, String> {
    let Some(value) = manifest.get(section) else {
        return Ok(Vec::new());
    };
    let name = manifest
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let object = value
        .as_object()
        .ok_or_else(|| format!("desktop package set: {name} has invalid {section}"))?;
    Ok(object.keys().cloned().collect())
}

/// Select workspace dependencies rooted at dsh and its private Host; npm resolves external
/// packages. `workspace_names` is the set of package names declared by the repository's
/// pnpm workspace, supplied by the caller since workspace enumeration lives outside this
/// unit's ownership boundary.
pub fn select_desktop_package_closure(
    available: &BTreeMap<String, PackedDesktopPackage>,
    target: DesktopTargetPlatform,
    workspace_names: &std::collections::BTreeSet<String>,
) -> Result<Vec<PackedDesktopPackage>, String> {
    let mut selected: BTreeMap<String, PackedDesktopPackage> = BTreeMap::new();

    fn visit(
        name: &str,
        available: &BTreeMap<String, PackedDesktopPackage>,
        workspace_names: &std::collections::BTreeSet<String>,
        selected: &mut BTreeMap<String, PackedDesktopPackage>,
        target: DesktopTargetPlatform,
    ) -> Result<(), String> {
        if selected.contains_key(name) {
            return Ok(());
        }
        let packed = available
            .get(name)
            .ok_or_else(|| {
                format!("desktop package set: packed inputs omit required package {name}")
            })?
            .clone();
        selected.insert(name.to_string(), packed.clone());
        for section in REQUIRED_DEPENDENCY_SECTIONS {
            for dependency in dependency_names(&packed.manifest, section)? {
                if available.contains_key(&dependency) {
                    visit(&dependency, available, workspace_names, selected, target)?;
                } else if workspace_names.contains(&dependency) {
                    return Err(format!(
                        "desktop package set: {name} requires unpacked package {dependency}"
                    ));
                }
            }
        }
        for dependency in dependency_names(&packed.manifest, OPTIONAL_DEPENDENCY_SECTION)? {
            if let Some(optional) = available.get(&dependency) {
                if supports_target(&optional.manifest, "os", target.platform)?
                    && supports_target(&optional.manifest, "cpu", target.arch)?
                {
                    visit(&dependency, available, workspace_names, selected, target)?;
                }
            }
        }
        Ok(())
    }

    for name in ROOT_PACKAGES {
        if !available.contains_key(name) {
            return Err(format!("desktop package set: packed inputs omit {name}"));
        }
        visit(name, available, workspace_names, &mut selected, target)?;
    }
    // BTreeMap iteration is already sorted by byte-wise key order, matching localeCompare
    // ordering for the ASCII names npm permits.
    Ok(selected.into_values().collect())
}

/// Require every private Host file used before the Desktop profile can pass its health check.
/// `files` are tarball paths rooted at `package/`.
pub fn assert_desktop_host_package_files(files: &[String]) -> Result<(), String> {
    let missing: Vec<String> = DESKTOP_HOST_RUNTIME_FILES
        .iter()
        .map(|file| format!("package/{file}"))
        .filter(|file| !files.iter().any(|available| available == file))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "desktop package set: {DESKTOP_HOST_PACKAGE} tarball omits required file(s): {}",
            missing.join(", ")
        ));
    }
    Ok(())
}

/// Read the package manifest from a `.tgz` tarball without external tools. The npm tarball
/// layout stores the manifest at `package/package.json`; gzip decoding requires the system
/// `tar`, matching the oracle's reliance on host tar.
pub fn packed_manifest(tarball: &Path) -> Result<serde_json::Value, String> {
    let output = std::process::Command::new("tar")
        .args(["-xOzf"])
        .arg(tarball)
        .arg("package/package.json")
        .output()
        .map_err(|error| format!("desktop package set: cannot read {tarball:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "desktop package set: {} has no package manifest",
            tarball.display()
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|_| {
        format!(
            "desktop package set: {} has no package manifest",
            tarball.display()
        )
    })?;
    if !value.is_object() {
        return Err(format!(
            "desktop package set: {} has no package manifest",
            tarball.display()
        ));
    }
    Ok(value)
}

/// List the files in a tarball rooted at `package/`, mirroring the oracle's `tarballFiles`.
pub fn tarball_files(tarball: &Path) -> Result<Vec<String>, String> {
    let output = std::process::Command::new("tar")
        .args(["-tzf"])
        .arg(tarball)
        .output()
        .map_err(|error| {
            format!(
                "desktop package set: cannot list {}: {error}",
                tarball.display()
            )
        })?;
    if !output.status.success() {
        return Err(format!(
            "desktop package set: cannot list {}",
            tarball.display()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect())
}

/// Enumerate packed tarballs from input directories, rejecting duplicates and empty inputs.
pub fn packed_packages(inputs: &[&Path]) -> Result<BTreeMap<String, PackedDesktopPackage>, String> {
    let mut available = BTreeMap::new();
    for input in inputs {
        let mut tarballs: Vec<PathBuf> = fs::read_dir(input)
            .map_err(|error| error.to_string())?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tgz"))
            .collect();
        tarballs.sort();
        if tarballs.is_empty() {
            return Err(format!(
                "desktop package set: {} contains no tarballs",
                input.display()
            ));
        }
        for tarball in tarballs {
            let manifest = packed_manifest(&tarball)?;
            let name = manifest
                .get("name")
                .and_then(|value| value.as_str())
                .filter(|name| !name.is_empty())
                .ok_or_else(|| {
                    format!(
                        "desktop package set: {} has no package name",
                        tarball.display()
                    )
                })?
                .to_string();
            if available.contains_key(&name) {
                return Err(format!(
                    "desktop package set: duplicate packed package {name}"
                ));
            }
            available.insert(name, PackedDesktopPackage { tarball, manifest });
        }
    }
    Ok(available)
}

/// Prepare a package set from release tarball directories.
pub fn prepare_desktop_package_set(
    inputs: &[&Path],
    output: &Path,
    target: DesktopTargetPlatform,
    workspace_names: &std::collections::BTreeSet<String>,
) -> Result<(), String> {
    let selected =
        select_desktop_package_closure(&packed_packages(inputs)?, target, workspace_names)?;
    let host = selected
        .iter()
        .find(|packed| {
            packed.manifest.get("name").and_then(|v| v.as_str()) == Some(DESKTOP_HOST_PACKAGE)
        })
        .ok_or_else(|| {
            format!("desktop package set: selected closure omits {DESKTOP_HOST_PACKAGE}")
        })?;
    assert_desktop_host_package_files(&tarball_files(&host.tarball)?)?;
    let _ = fs::remove_dir_all(output);
    let package_dir = output.join(DESKTOP_PACKAGES_DIR);
    fs::create_dir_all(&package_dir).map_err(|error| error.to_string())?;
    let mut records = Vec::new();
    for packed in &selected {
        let name = packed.manifest.get("name").and_then(|v| v.as_str());
        let version = packed.manifest.get("version").and_then(|v| v.as_str());
        let (name, version) = match (name, version) {
            (Some(name), Some(version)) => (name, version),
            _ => {
                return Err(format!(
                    "desktop package set: {} has no package identity",
                    packed.tarball.display()
                ));
            }
        };
        let file = packed
            .tarball
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .ok_or_else(|| {
                format!(
                    "desktop package set: {} has no package identity",
                    packed.tarball.display()
                )
            })?;
        let destination = package_dir.join(&file);
        if destination.exists() {
            return Err(format!(
                "desktop package set: {} already exists",
                destination.display()
            ));
        }
        fs::copy(&packed.tarball, &destination).map_err(|error| error.to_string())?;
        let body = fs::read(&destination).map_err(|error| error.to_string())?;
        records.push(DesktopCorePackageRecord {
            name: name.to_string(),
            version: version.to_string(),
            file,
            bytes: body.len() as u64,
            integrity: format!("sha512-{}", sha512_base64(&body)),
        });
    }
    let descriptor = serde_json::json!({ "schemaVersion": 1, "packages": records });
    let validated = parse_desktop_core_package_set(&descriptor, None)?;
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&serde_json::json!(validated)).unwrap_or_default()
    );
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(output.join(DESKTOP_PACKAGE_SET_FILE))
        .map_err(|error| error.to_string())?;
    file.write_all(text.as_bytes())
        .map_err(|error| error.to_string())?;
    file.flush().map_err(|error| error.to_string())
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(name: &str, dependencies: &[(&str, &str)]) -> serde_json::Value {
        let deps: serde_json::Map<String, serde_json::Value> = dependencies
            .iter()
            .map(|(key, value)| {
                (
                    key.to_string(),
                    serde_json::Value::String(value.to_string()),
                )
            })
            .collect();
        serde_json::json!({ "name": name, "version": "1.0.0", "dependencies": deps })
    }

    fn packed(name: &str, manifest: serde_json::Value) -> (String, PackedDesktopPackage) {
        (
            name.to_string(),
            PackedDesktopPackage {
                tarball: PathBuf::from(format!("/tmp/{name}.tgz")),
                manifest,
            },
        )
    }

    #[test]
    fn closure_follows_required_sections_only() {
        let mut available = BTreeMap::new();
        let host = manifest("@deepseek-ai/dsh-desktop-host", &[]);
        let cli = manifest(
            "@deepseek-ai/dsh",
            &[
                ("@deepseek-ai/dsh-desktop-host", "workspace:*"),
                ("external", "1.0.0"),
            ],
        );
        available.insert(
            packed("@deepseek-ai/dsh-desktop-host", host).0,
            packed(
                "@deepseek-ai/dsh-desktop-host",
                serde_json::json!({"name":"@deepseek-ai/dsh-desktop-host","version":"1.0.0"}),
            )
            .1,
        );
        available.insert(
            packed("@deepseek-ai/dsh", cli.clone()).0,
            packed("@deepseek-ai/dsh", cli).1,
        );
        let workspace = std::collections::BTreeSet::from([
            "@deepseek-ai/dsh".to_string(),
            "@deepseek-ai/dsh-desktop-host".to_string(),
        ]);
        let target = DesktopTargetPlatform {
            platform: "darwin",
            arch: "arm64",
        };
        let closure = select_desktop_package_closure(&available, target, &workspace).unwrap();
        assert_eq!(closure.len(), 2);
    }

    #[test]
    fn closure_rejects_unpacked_workspace_dependency() {
        let mut available = BTreeMap::new();
        available.insert(
            "@deepseek-ai/dsh".to_string(),
            PackedDesktopPackage {
                tarball: PathBuf::from("/tmp/dsh.tgz"),
                manifest: manifest(
                    "@deepseek-ai/dsh",
                    &[("@deepseek-ai/dsh-desktop-host", "workspace:*")],
                ),
            },
        );
        available.insert(
            "@deepseek-ai/dsh-desktop-host".to_string(),
            PackedDesktopPackage {
                tarball: PathBuf::from("/tmp/host.tgz"),
                manifest: manifest(
                    "@deepseek-ai/dsh-desktop-host",
                    &[("@deepseek-ai/dsh-missing", "workspace:*")],
                ),
            },
        );
        let workspace = std::collections::BTreeSet::from(["@deepseek-ai/dsh-missing".to_string()]);
        let target = DesktopTargetPlatform {
            platform: "darwin",
            arch: "arm64",
        };
        let error = select_desktop_package_closure(&available, target, &workspace).unwrap_err();
        assert!(error.contains("requires unpacked package"));
    }

    #[test]
    fn os_cpu_negation_excludes_target() {
        let value = serde_json::json!({ "name": "x", "os": ["!win32"] });
        assert!(!supports_target(&value, "os", "win32").unwrap());
        assert!(supports_target(&value, "os", "darwin").unwrap());
        let any = serde_json::json!({ "name": "x", "os": ["any"] });
        assert!(supports_target(&any, "os", "win32").unwrap());
    }

    #[test]
    fn host_file_assertion_names_missing_files() {
        assert!(
            assert_desktop_host_package_files(&[
                "package/lib/index.js".to_string(),
                "package/lib/cli.js".to_string()
            ])
            .is_ok()
        );
        let error = assert_desktop_host_package_files(&[]).unwrap_err();
        assert!(error.contains("package/lib/index.js"));
    }
}
