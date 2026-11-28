//! Desktop runtime/project path glue shared by the native shell and Host.
//!
//! Oracle: `apps/desktop/src/project-manager.ts` and the runtime/project
//! arguments of `apps/desktop-host/src/index.ts`. This module owns filesystem
//! facts only; plugin activation stays in the Host composition root.

use serde_json::json;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const PROJECT_MANIFEST: &str = "package.json";
const PROJECT_WORKSPACE: &str = "pnpm-workspace.yaml";
const PROFILE_PATCH: &str = "cordis.patch.yml";
const WORKSPACE: &str = "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n";
const PATCH_TEMPLATE: &str = "# Your patch layer for this dsh profile, applied after every bundle layer:\n# a top-level YAML array of loader patch entries (id-targeted config\n# overrides, disables, and insert lists; `!!js` expressions allowed).\n[]\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopRuntimeLayout {
    pub runtime_dir: PathBuf,
    pub project_dir: PathBuf,
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn looks_like_install(anchor: &Path) -> bool {
    anchor
        .join("node_modules/@deepseek-ai/dsh/package.json")
        .is_file()
        || anchor.join("apps/cli/package.json").is_file()
        || anchor
            .join("node_modules/@deepseek-ai/dsh-base/package.json")
            .is_file()
}

/// Discover the immutable package runtime. Explicit environment wins; source
/// launches then inspect executable/current-directory ancestors. The final
/// compile-time fallback is development-only and never used when a packaged
/// launcher supplies `DSH_DESKTOP_RUNTIME_DIR`.
pub fn discover_runtime_dir() -> PathBuf {
    if let Some(path) =
        non_empty_env("DSH_DESKTOP_RUNTIME_DIR").or_else(|| non_empty_env("DSH_RUNTIME_DIR"))
    {
        return path;
    }
    for seed in [
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf)),
        std::env::current_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(found) = seed
            .ancestors()
            .find(|ancestor| looks_like_install(ancestor))
        {
            return found.to_path_buf();
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir)
}

/// Harness home precedence from `packages/util/home-paths`: `DSH_HOME`, then
/// the operating-system home's `.dsh` directory.
pub fn dsh_home() -> PathBuf {
    non_empty_env("DSH_HOME").unwrap_or_else(|| user_home().join(".dsh"))
}

/// Resolve runtime/project locations for one shell-owned Desktop instance.
/// The project argument is the shared mutable `profiles/desktop` directory,
/// not the single-instance control directory.
pub fn layout(_instance_dir: &Path) -> DesktopRuntimeLayout {
    let project_dir = non_empty_env("DSH_DESKTOP_PROJECT_DIR")
        .unwrap_or_else(|| dsh_home().join("profiles").join("desktop"));
    DesktopRuntimeLayout {
        runtime_dir: discover_runtime_dir(),
        project_dir,
    }
}

fn write_missing(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.try_exists()? {
        return Ok(());
    }
    let temporary = path.with_extension("dsh-new");
    let result = (|| {
        let mut file = fs::File::create_new(&temporary)?;
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if result.is_ok() {
        match fs::rename(&temporary, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
        }
    }
    let _ = fs::remove_file(&temporary);
    result
}

/// Initialize the mutable development project profile if this is its first
/// launch. Existing user metadata is never overwritten.
pub fn ensure_project_profile(project_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(project_dir)?;
    let profile_name = project_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("desktop");
    let manifest = json!({
        "name": format!("dsh-profile-{profile_name}"),
        "private": true,
        "dependencies": {},
        "dsh": { "profile": { "bundles": [
            "@deepseek-ai/dsh-base",
            "@deepseek-ai/dsh-web-app"
        ] } }
    });
    let manifest = format!("{}\n", serde_json::to_string_pretty(&manifest)?);
    write_missing(&project_dir.join(PROJECT_MANIFEST), manifest.as_bytes())?;
    write_missing(&project_dir.join(PROJECT_WORKSPACE), WORKSPACE.as_bytes())?;
    write_missing(&project_dir.join(PROFILE_PATCH), PATCH_TEMPLATE.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_initialization_is_additive() {
        let root =
            std::env::temp_dir().join(format!("dsh-desktop-project-{}", uuid::Uuid::new_v4()));
        ensure_project_profile(&root).unwrap();
        let manifest = root.join(PROJECT_MANIFEST);
        let original = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, "{\"custom\":true}\n").unwrap();
        ensure_project_profile(&root).unwrap();
        assert_eq!(
            fs::read_to_string(&manifest).unwrap(),
            "{\"custom\":true}\n"
        );
        assert!(original.contains("@deepseek-ai/dsh-web-app"));
        assert!(original.contains("dsh-profile-"));
        let _ = fs::remove_dir_all(root);
    }
}
