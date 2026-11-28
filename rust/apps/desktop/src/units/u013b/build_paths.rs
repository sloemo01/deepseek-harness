//! Resolve target-owned Desktop outputs and shared package caches.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const SUPPORTED_TARGETS: [&str; 3] = ["mac-arm64", "mac-x64", "win-x64"];

pub type DesktopEnvironment<'a> = &'a HashMap<String, String>;

fn env<'a>(environment: DesktopEnvironment<'a>, name: &str) -> Option<&'a str> {
    environment.get(name).map(String::as_str)
}

/// Resolve the fixed build target selected by a packaging environment.
pub fn resolve_desktop_build_target(
    environment: DesktopEnvironment<'_>,
    host_platform: &str,
    host_arch: &str,
) -> Result<String, String> {
    let platform = env(environment, "DSH_DESKTOP_TARGET_PLATFORM")
        .or_else(|| env(environment, "npm_config_platform"))
        .unwrap_or(host_platform);
    let arch = env(environment, "DSH_DESKTOP_TARGET_ARCH")
        .or_else(|| env(environment, "npm_config_arch"))
        .unwrap_or(if matches!(platform, "win32" | "win") {
            "x64"
        } else {
            host_arch
        });
    let os = match platform {
        "darwin" => "mac",
        "win32" | "win" => "win",
        other => other,
    };
    let target = format!("{os}-{arch}");
    if !SUPPORTED_TARGETS.contains(&target.as_str()) {
        return Err(format!("desktop build paths: unsupported target {target}"));
    }
    Ok(target)
}

pub fn assert_supported_target(target: &str) -> Result<(), String> {
    if SUPPORTED_TARGETS.contains(&target) {
        Ok(())
    } else {
        Err(format!("desktop build paths: unsupported target {target}"))
    }
}

/// Mutable preparation and artifact directories owned by one release target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopTargetBuildPaths {
    pub root: PathBuf,
    pub artifacts: PathBuf,
    pub unsigned_artifacts: PathBuf,
    pub unnotarized_artifacts: PathBuf,
    pub runtime: PathBuf,
    pub package_set: PathBuf,
    pub dsh: PathBuf,
    pub dsh_pnpm: PathBuf,
    pub electron: PathBuf,
    pub packed_dsh: PathBuf,
    pub packed_vendor: PathBuf,
    pub packed_landlock: PathBuf,
    pub downloads: PathBuf,
    pub pnpm_store: PathBuf,
}

/// Return target paths plus shared download and package caches.
pub fn desktop_target_build_paths(
    target: &str,
    environment: DesktopEnvironment<'_>,
    app_root: &Path,
) -> Result<DesktopTargetBuildPaths, String> {
    assert_supported_target(target)?;
    let build_root = app_root.join(".desktop-build");
    let cache_root = env(environment, "DSH_DESKTOP_PACKAGE_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| build_root.clone());
    if cache_root.as_os_str().is_empty()
        || !cache_root.is_absolute()
        || cache_root.to_string_lossy().contains('\0')
    {
        return Err(
            "desktop package: DSH_DESKTOP_PACKAGE_CACHE_DIR must be a nonempty absolute directory"
                .into(),
        );
    }
    let root = build_root.join("targets").join(target);
    let packed = root.join("packed");
    Ok(DesktopTargetBuildPaths {
        artifacts: root.join("artifacts"),
        unsigned_artifacts: root.join("unsigned-artifacts"),
        unnotarized_artifacts: root.join("unnotarized-artifacts"),
        runtime: root.join("runtime"),
        package_set: root.join("package-set"),
        dsh: root.join("dsh"),
        dsh_pnpm: root.join("dsh-pnpm"),
        electron: root.join("electron"),
        packed_dsh: packed.join("dsh"),
        packed_vendor: packed.join("vendor"),
        packed_landlock: packed.join("landlock"),
        downloads: cache_root.join("downloads"),
        pnpm_store: cache_root.join("pnpm-store"),
        root,
    })
}

/// Platform and architecture of the payload one release target prepares.
pub fn desktop_target_platform(target: &str) -> Result<(&'static str, &'static str), String> {
    assert_supported_target(target)?;
    Ok(match target {
        "mac-arm64" => ("darwin", "arm64"),
        "mac-x64" => ("darwin", "x64"),
        "win-x64" => ("win32", "x64"),
        _ => unreachable!(),
    })
}

pub fn resolve_desktop_target_build_paths(
    environment: DesktopEnvironment<'_>,
    host_platform: &str,
    host_arch: &str,
    app_root: &Path,
) -> Result<DesktopTargetBuildPaths, String> {
    desktop_target_build_paths(
        &resolve_desktop_build_target(environment, host_platform, host_arch)?,
        environment,
        app_root,
    )
}

/// Primary-runtime directory an unpackaged development launch uses.
pub fn development_runtime_directory(
    environment: DesktopEnvironment<'_>,
    host_platform: &str,
    host_arch: &str,
    app_root: &Path,
) -> Result<PathBuf, String> {
    Ok(
        resolve_desktop_target_build_paths(environment, host_platform, host_arch, app_root)?
            .runtime
            .join("primary-runtime"),
    )
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DesktopArtifactMode {
    pub unsigned: bool,
    pub skip_notarization: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopArtifactOutput {
    pub directory: PathBuf,
    pub suffix: &'static str,
}

/// Select output directory and filename suffix for one packaging mode.
pub fn desktop_artifact_output(
    paths: &DesktopTargetBuildPaths,
    mode: DesktopArtifactMode,
) -> DesktopArtifactOutput {
    if mode.unsigned {
        DesktopArtifactOutput {
            directory: paths.unsigned_artifacts.clone(),
            suffix: "-unsigned",
        }
    } else if mode.skip_notarization {
        DesktopArtifactOutput {
            directory: paths.unnotarized_artifacts.clone(),
            suffix: "-unnotarized",
        }
    } else {
        DesktopArtifactOutput {
            directory: paths.artifacts.clone(),
            suffix: "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_resolution_and_artifact_modes() {
        let env = HashMap::new();
        assert_eq!(
            resolve_desktop_build_target(&env, "darwin", "arm64").unwrap(),
            "mac-arm64"
        );
        assert_eq!(
            resolve_desktop_build_target(&env, "win32", "arm64").unwrap(),
            "win-x64"
        );
        assert!(resolve_desktop_build_target(&env, "linux", "x64").is_err());
        let root = Path::new(if cfg!(windows) { "C:/app" } else { "/app" });
        let paths = desktop_target_build_paths("mac-x64", &env, root).unwrap();
        assert_eq!(
            desktop_artifact_output(
                &paths,
                DesktopArtifactMode {
                    unsigned: true,
                    skip_notarization: false
                }
            )
            .suffix,
            "-unsigned"
        );
        assert_eq!(
            desktop_target_platform("win-x64").unwrap(),
            ("win32", "x64")
        );
    }
}
