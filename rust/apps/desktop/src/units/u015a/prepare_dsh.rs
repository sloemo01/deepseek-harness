//! Rust port of the self-contained logic in `apps/desktop/scripts/prepare-dsh.ts`:
//! release identity validation, lockfile hashing, and the isolated pnpm invocation
//! environment. The oracle's stage orchestration depends on runtime-tree, patch, and
//! signing modules owned by other migration units; those steps integrate through the
//! packaging-step seam rather than being duplicated here.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{
    hash::sha256_hex,
    types::{DESKTOP_PACKAGE_SET_FILE, DESKTOP_PACKAGES_DIR, DesktopRelease},
};

/// Read a package manifest's version or reject the subject.
pub fn manifest_version(path: &Path, subject: &str) -> Result<String, String> {
    let contents = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let manifest: serde_json::Value =
        serde_json::from_str(&contents).map_err(|error| error.to_string())?;
    match manifest.get("version").and_then(|value| value.as_str()) {
        Some(version) => Ok(version.to_string()),
        None => Err(format!("desktop runtime: {subject} has no version")),
    }
}

/// The shell release binds exactly the same version of `@deepseek-ai/dsh`.
pub fn desktop_release_version(app_root: &Path, repository_root: &Path) -> Result<String, String> {
    let version = manifest_version(&app_root.join("package.json"), "desktop package")?;
    let dsh_version = manifest_version(&repository_root.join("package.json"), "root dsh package")?;
    if version != dsh_version {
        return Err(format!(
            "desktop runtime: Electron {version} must bind the same version of @deepseek-ai/dsh, found {dsh_version}"
        ));
    }
    Ok(version)
}

/// Assemble the release identity from the prepared runtime versions file.
pub fn desktop_release(
    app_root: &Path,
    repository_root: &Path,
    runtime_root: &Path,
    host_protocol_version: u32,
) -> Result<DesktopRelease, String> {
    let version = desktop_release_version(app_root, repository_root)?;
    let runtime_contents = fs::read_to_string(runtime_root.join("versions.json"))
        .map_err(|error| error.to_string())?;
    let runtime: serde_json::Value =
        serde_json::from_str(&runtime_contents).map_err(|error| error.to_string())?;
    let node = runtime.get("node").and_then(|value| value.as_str());
    let pnpm = runtime.get("pnpm").and_then(|value| value.as_str());
    let (Some(node), Some(pnpm)) = (node, pnpm) else {
        return Err("dsh desktop: invalid desktop release metadata".to_string());
    };
    Ok(DesktopRelease {
        schema_version: 1,
        version,
        host_protocol_version,
        node_version: node.to_string(),
        pnpm_version: pnpm.to_string(),
    })
}

/// Hash the generated lockfile exactly as the oracle logs it.
pub fn lockfile_sha256(build_root: &Path) -> Result<String, String> {
    let contents =
        fs::read(build_root.join("pnpm-lock.yaml")).map_err(|error| error.to_string())?;
    Ok(sha256_hex(&contents))
}

/// Environment filter for pnpm child processes: drop Node and Desktop release settings,
/// plus any npm/pnpm/corepack overrides.
pub fn pnpm_child_environment(parent: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    parent
        .iter()
        .filter(|(name, _)| {
            if name.as_str() == "NODE_OPTIONS"
                || name.as_str() == "NODE_PATH"
                || name.starts_with("DSH_DESKTOP_")
            {
                return false;
            }
            let lower = name.to_ascii_lowercase();
            !(lower.starts_with("npm_")
                || lower.starts_with("pnpm_")
                || lower.starts_with("corepack_"))
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Arguments passed to the pnpm launcher for one command, in oracle order.
pub fn pnpm_args(
    registry: &str,
    store_root: &Path,
    user_config: &Path,
    command: &[&str],
) -> Vec<String> {
    let mut args = vec![
        format!("--config.registry={registry}"),
        format!("--config.store-dir={}", store_root.display()),
        "--config.verify-store-integrity=true".to_string(),
        "--config.package-import-method=copy".to_string(),
        "--config.enable-global-virtual-store=false".to_string(),
        format!("--config.userconfig={}", user_config.display()),
    ];
    args.extend(command.iter().map(|arg| arg.to_string()));
    args
}

/// Prepare the isolated pnpm config directory with an empty user npmrc.
pub fn prepare_pnpm_config(pnpm_build_state: &Path) -> Result<PathBuf, String> {
    let config = pnpm_build_state.join("config");
    fs::create_dir_all(&config).map_err(|error| error.to_string())?;
    let user_config = config.join("npmrc");
    fs::write(&user_config, "").map_err(|error| error.to_string())?;
    Ok(user_config)
}

/// Layout of the runtime build derived from the oracle's build-paths resolution. Paths are
/// supplied by the integration because `desktop-build-paths` is owned by another unit.
pub struct RuntimeBuildLayout {
    pub build_root: PathBuf,
    pub store_root: PathBuf,
    pub runtime_root: PathBuf,
    pub pnpm_build_state: PathBuf,
    pub package_set_root: PathBuf,
    pub dsh_output_root: PathBuf,
}

/// Stage the package-set inputs into the build root, mirroring `runtime:stage-packages`.
pub fn stage_packages(layout: &RuntimeBuildLayout) -> Result<(), String> {
    fs::copy(
        layout.package_set_root.join(DESKTOP_PACKAGE_SET_FILE),
        layout.build_root.join(DESKTOP_PACKAGE_SET_FILE),
    )
    .map_err(|error| error.to_string())?;
    copy_dir_recursive(
        &layout.package_set_root.join(DESKTOP_PACKAGES_DIR),
        &layout.build_root.join(DESKTOP_PACKAGES_DIR),
    )
}

fn copy_dir_recursive(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|error| error.to_string())?;
    for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let target = destination.join(entry.file_name());
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_environment_drops_release_and_node_settings() {
        let parent = BTreeMap::from([
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("NODE_OPTIONS".to_string(), "--x".to_string()),
            ("NODE_PATH".to_string(), "/y".to_string()),
            ("DSH_DESKTOP_APP_ID".to_string(), "com.x".to_string()),
            ("npm_config_registry".to_string(), "https://x".to_string()),
            ("PNPM_HOME".to_string(), "/z".to_string()),
            ("COREPACK_ROOT".to_string(), "/w".to_string()),
        ]);
        let out = pnpm_child_environment(&parent);
        assert_eq!(out.len(), 1);
        assert!(out.contains_key("PATH"));
    }

    #[test]
    fn pnpm_args_preserve_oracle_order() {
        let args = pnpm_args(
            "https://registry.example.com",
            Path::new("/store"),
            Path::new("/config/npmrc"),
            &["install", "--lockfile-only"],
        );
        assert_eq!(args[0], "--config.registry=https://registry.example.com");
        assert_eq!(args[2], "--config.verify-store-integrity=true");
        assert_eq!(args[6], "install");
        assert_eq!(args[7], "--lockfile-only");
    }
}
