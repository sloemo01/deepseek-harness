//! Runtime preparation helpers mirrored from the Desktop packaging scripts.

use super::common::*;
use dsh_prelude::{
    anyhow::bail,
    serde_json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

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

pub fn desktop_target_build_paths(
    target: DesktopTargetName,
    app_root: impl AsRef<Path>,
    cache_root: Option<&Path>,
) -> DesktopTargetBuildPaths {
    let root = app_root
        .as_ref()
        .join(".desktop-build/targets")
        .join(target.as_str());
    let packed = root.join("packed");
    let cache_root = cache_root
        .map(Path::to_path_buf)
        .unwrap_or_else(|| app_root.as_ref().join(".desktop-build/cache"));
    DesktopTargetBuildPaths {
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
    }
}

pub fn resolve_desktop_build_target(
    env: &Environment,
    host_platform: &str,
    host_arch: &str,
) -> Result<DesktopTargetName> {
    let platform = env
        .get("DSH_DESKTOP_TARGET_PLATFORM")
        .or_else(|| env.get("npm_config_platform"))
        .map(String::as_str)
        .unwrap_or(host_platform);
    let arch = env
        .get("DSH_DESKTOP_TARGET_ARCH")
        .or_else(|| env.get("npm_config_arch"))
        .map(String::as_str)
        .unwrap_or(host_arch);
    let target = match (platform, arch) {
        ("darwin", "arm64") => "mac-arm64",
        ("darwin", "x64") => "mac-x64",
        ("win32", _) => "win-x64",
        _ => {
            return Err(dsh_prelude::anyhow::anyhow!(
                "desktop package: unsupported target {platform}-{arch}"
            ));
        }
    };
    DesktopTargetName::parse(target)
}

/// Copy the runtime command launchers. `prepareDesktopCli` and
/// `prepareCommandLink` are owned by another migration unit; the native
/// implementation performs the file copies whose behavior is local to this script.
pub fn prepare_cli(
    target: &Target,
    runtime_root: impl AsRef<Path>,
    scripts_root: impl AsRef<Path>,
    electron_root: impl AsRef<Path>,
) -> Result<()> {
    let runtime_root = runtime_root.as_ref();
    let scripts_root = scripts_root.as_ref();
    copy_tree(&scripts_root.join("node-bin"), &runtime_root.join("bin"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let node = runtime_root.join("bin/node");
        if node.exists() {
            fs::set_permissions(node, fs::Permissions::from_mode(0o755))?;
        }
    }
    let cli = runtime_root.join("cli");
    fs::create_dir_all(&cli)?;
    if target.platform == "darwin" {
        let plist = electron_root
            .as_ref()
            .join("Electron.app/Contents/Info.plist");
        let minimum = command_stdout(
            "/usr/libexec/PlistBuddy",
            &[
                "-c",
                "Print LSMinimumSystemVersion",
                &plist.to_string_lossy(),
            ],
            None,
        )?;
        fs::write(cli.join("minimum-system-version.txt"), minimum.trim())?;
    }
    let app_lib = scripts_root
        .parent()
        .unwrap_or(scripts_root)
        .join("lib/command-manager-entry.js");
    if app_lib.exists() {
        fs::copy(app_lib, cli.join("command-manager.js"))?;
    }
    let command_path = scripts_root.join("command-path.ps1");
    if command_path.exists() {
        fs::copy(command_path, cli.join("command-path.ps1"))?;
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    if !source.exists() {
        return Ok(());
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.metadata()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if entry.metadata()?.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn write_runtime_versions(
    runtime_root: impl AsRef<Path>,
    node: &str,
    pnpm: &str,
) -> Result<()> {
    fs::write(
        runtime_root.as_ref().join("versions.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&serde_json::json!({
                "schemaVersion": 1,
                "node": node,
                "pnpm": pnpm,
            }))?
        ),
    )?;
    Ok(())
}

pub fn smoke_primary_runtime_manifest(root: impl AsRef<Path>) -> Result<()> {
    let root = root.as_ref();
    let manifest: Value = serde_json::from_str(&fs::read_to_string(root.join("runtime.json"))?)?;
    let platform = manifest
        .get("platform")
        .and_then(Value::as_str)
        .unwrap_or("");
    let arch = manifest.get("arch").and_then(Value::as_str).unwrap_or("");
    if platform != std::env::consts::OS || arch != std::env::consts::ARCH {
        return Ok(());
    }
    if manifest
        .get("pythonPackages")
        .and_then(Value::as_object)
        .is_none_or(|packages| packages.is_empty())
    {
        bail!(
            "primary runtime: missing Python distribution versions; prepare the payload before running its smoke checks."
        );
    }
    let components = manifest.get("components").and_then(Value::as_object);
    let has_node = components.is_some_and(|components| components.contains_key("node"))
        || manifest.get("node").is_some();
    let has_pnpm = components.is_some_and(|components| components.contains_key("pnpm"))
        || manifest.get("pnpm").is_some();
    if !has_node || !has_pnpm {
        bail!("primary runtime: the Desktop payload must declare node and pnpm components.");
    }
    Ok(())
}

/// Caller-owned Electron artifact acquisition. Production callers bind the
/// native download implementation; tests can bind a fixture transport.
#[dsh_prelude::async_trait]
pub trait ElectronArtifactProvider: Send + Sync {
    async fn download(&self, version: &str, target: &Target, cache_root: &Path) -> Result<PathBuf>;
}

async fn extract_electron_zip(archive: &Path, destination: &Path, target: &Target) -> Result<()> {
    fs::create_dir_all(destination)?;
    let output = if target.platform == "darwin" {
        std::process::Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(archive)
            .arg(destination)
            .output()?
    } else if target.platform == "win32" {
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Expand-Archive -LiteralPath $args[0] -DestinationPath $args[1] -Force",
            ])
            .arg(archive)
            .arg(destination)
            .output()?
    } else {
        std::process::Command::new("/usr/bin/unzip")
            .arg("-q")
            .arg(archive)
            .arg("-d")
            .arg(destination)
            .output()?
    };
    if !output.status.success() {
        bail!("extract:electron failed");
    }
    Ok(())
}

pub async fn prepare_electron_with(
    provider: &dyn ElectronArtifactProvider,
    electron_version: &str,
    target: &Target,
    paths: &DesktopTargetBuildPaths,
) -> Result<String> {
    let archive = provider
        .download(electron_version, target, &paths.downloads)
        .await?;
    if paths.electron.exists() {
        fs::remove_dir_all(&paths.electron)?;
    }
    extract_electron_zip(&archive, &paths.electron, target).await?;
    let executable = paths.electron.join(if target.platform == "win32" {
        "electron.exe"
    } else {
        "Electron.app/Contents/MacOS/Electron"
    });
    let output = std::process::Command::new(executable)
        .args(["-p", "process.versions.node"])
        .env("ELECTRON_RUN_AS_NODE", "1")
        .output()?;
    if !output.status.success() {
        bail!("desktop runtime: unable to determine embedded Node version");
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Prepare the shared primary runtime through an injected native builder. The
/// builder owns package acquisition; this script owns target selection, output
/// location, deferral, and the mandatory smoke contract.
pub async fn prepare_primary_runtime_with<F, Fut>(
    paths: &DesktopTargetBuildPaths,
    target: DesktopTargetName,
    version: &str,
    defer_smoke: bool,
    builder: F,
) -> Result<()>
where
    F: FnOnce(DesktopTargetName, PathBuf, PathBuf, String) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    builder(
        target,
        paths.runtime.clone(),
        paths.downloads.clone(),
        version.to_owned(),
    )
    .await?;
    if !defer_smoke {
        smoke_primary_runtime_manifest(paths.runtime.join("primary-runtime"))?;
    }
    Ok(())
}

pub async fn prepare_runtime_with<F, Fut>(
    target: DesktopTargetName,
    paths: &DesktopTargetBuildPaths,
    scripts_root: impl AsRef<Path>,
    electron_version: &str,
    product_version: &str,
    defer_primary_smoke: bool,
    provider: &dyn ElectronArtifactProvider,
    primary_builder: F,
) -> Result<()>
where
    F: FnOnce(DesktopTargetName, PathBuf, PathBuf, String) -> Fut + Send,
    Fut: std::future::Future<Output = Result<()>>,
{
    if paths.runtime.exists() {
        fs::remove_dir_all(&paths.runtime)?;
    }
    fs::create_dir_all(&paths.runtime)?;
    let platform = target.platform();
    let node = prepare_electron_with(provider, electron_version, &platform, paths).await?;
    primary_builder(
        target,
        paths.runtime.clone(),
        paths.downloads.clone(),
        product_version.to_owned(),
    )
    .await?;
    if !defer_primary_smoke {
        smoke_primary_runtime_manifest(paths.runtime.join("primary-runtime"))?;
    }
    let primary_manifest: Value = serde_json::from_str(&fs::read_to_string(
        paths.runtime.join("primary-runtime/runtime.json"),
    )?)?;
    let pnpm = primary_manifest
        .pointer("/components/pnpm/version")
        .or_else(|| primary_manifest.pointer("/pnpm/version"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!(
                "desktop runtime: primary-runtime manifest has no pnpm version"
            )
        })?;
    prepare_cli(&platform, &paths.runtime, scripts_root, &paths.electron)?;
    write_runtime_versions(&paths.runtime, &node, pnpm)?;
    Ok(())
}
