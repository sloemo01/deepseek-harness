//! Migration unit `u018c`: bundled Python SDK runtime resolution.
//!
//! This native unit mirrors the Python runtime package's filesystem contract:
//! platform executable naming, required sidecars, download-manifest validation,
//! explicit dev-node carrier selection, resource-cache identity checks, Office
//! launch resolution, and bootstrap routing decisions.

use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::Value;

pub const PACKAGE_METADATA_FILENAME: &str = "deepseek-harness-runtime.json";
pub const RUNTIME_MODE_ENV_VAR: &str = "DSH_RUNTIME_MODE";
pub const RESOURCE_CACHE_ENV_VAR: &str = "DSH_RESOURCE_CACHE";
pub const OFFICE_SIDECAR_ENV_VAR: &str = "DSH_OFFICE_SIDECAR";
pub const RUNTIME_DOWNLOAD_ENV_VAR: &str = "DSH_RUNTIME_DOWNLOAD";
pub const SUBPROCESS_RUNNER_ENV_VAR: &str = "DSH_SUBPROCESS_RUNNER";

/// Supported platform identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimePlatform {
    LinuxX64,
    LinuxArm64,
    MacosX64,
    MacosArm64,
    WinX64,
}

impl RuntimePlatform {
    pub fn tag(self) -> &'static str {
        match self {
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
            Self::MacosX64 => "macos-x64",
            Self::MacosArm64 => "macos-arm64",
            Self::WinX64 => "win-x64",
        }
    }

    pub fn manifest_target(self) -> &'static str {
        match self {
            Self::MacosX64 => "mac-x64",
            Self::MacosArm64 => "mac-arm64",
            other => other.tag(),
        }
    }

    pub fn python_platform(self) -> &'static str {
        match self {
            Self::MacosX64 | Self::MacosArm64 => "darwin",
            Self::WinX64 => "win32",
            _ => "linux",
        }
    }

    pub fn arch(self) -> &'static str {
        if matches!(self, Self::LinuxArm64 | Self::MacosArm64) {
            "arm64"
        } else {
            "x64"
        }
    }

    pub fn exe_suffix(self) -> &'static str {
        if self == Self::WinX64 { ".exe" } else { "" }
    }

    pub fn from_parts(platform: &str, arch: &str) -> Option<Self> {
        match (platform, arch) {
            ("linux", "x86_64" | "amd64") => Some(Self::LinuxX64),
            ("linux", "aarch64" | "arm64") => Some(Self::LinuxArm64),
            ("darwin", "x86_64" | "amd64") => Some(Self::MacosX64),
            ("darwin", "aarch64" | "arm64") => Some(Self::MacosArm64),
            ("win32", "x86_64" | "amd64") => Some(Self::WinX64),
            _ => None,
        }
    }
}

/// Acquisition hint shared by every missing-carrier diagnostic.
pub fn exe_acquisition_hint() -> String {
    format!(
        "Two ways to get the executable: run `scripts/build-exe-for-python-sdk.ts` (via tsx) in a deepseek-harness checkout, or install the matching `deepseek-harness-runtime-bin` platform wheel retained by the `build-exe-for-python-sdk` CI workflow. For local development against a repo source build, explicitly select the dev-only node carrier with {RUNTIME_MODE_ENV_VAR}=node (or resolve_bundled_launch_args('node'))."
    )
}

/// Paths of the single-file exe carrier and mandatory sidecars.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExeCarrierPaths {
    pub executable: PathBuf,
    pub ripgrep: PathBuf,
    pub spawn_helper: Option<PathBuf>,
    pub downloads_dir: PathBuf,
}

pub fn exe_carrier_paths(package_dir: &Path, platform: RuntimePlatform) -> ExeCarrierPaths {
    let executable = package_dir.join("runtime").join(format!(
        "deepseek-harness-sdk-runtime-{}{}",
        platform.tag(),
        platform.exe_suffix()
    ));
    let ripgrep = if platform == RuntimePlatform::WinX64 {
        executable.with_file_name(format!(
            "{}-rg.exe",
            executable
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
        ))
    } else {
        PathBuf::from(format!("{}-rg", executable.display()))
    };
    let spawn_helper = matches!(
        platform,
        RuntimePlatform::MacosX64 | RuntimePlatform::MacosArm64
    )
    .then(|| PathBuf::from(format!("{}-spawn-helper", executable.display())));
    ExeCarrierPaths {
        executable,
        ripgrep,
        spawn_helper,
        downloads_dir: package_dir.join("runtime").join(platform.tag()),
    }
}

/// Validate existence of package metadata and the production exe carrier.
pub fn validate_exe_carrier(
    package_dir: &Path,
    platform: RuntimePlatform,
) -> Result<ExeCarrierPaths, String> {
    let metadata = package_dir.join(PACKAGE_METADATA_FILENAME);
    if !metadata.is_file() {
        return Err(format!(
            "deepseek-harness-runtime-bin is missing {}",
            metadata.display()
        ));
    }
    let paths = exe_carrier_paths(package_dir, platform);
    if !paths.executable.is_file() {
        return Err(format!(
            "deepseek-harness-runtime-bin is missing the runtime executable at {}. {}",
            paths.executable.display(),
            exe_acquisition_hint()
        ));
    }
    if !paths.ripgrep.is_file() {
        return Err(format!(
            "deepseek-harness-runtime-bin is missing the ripgrep sidecar at {}. {}",
            paths.ripgrep.display(),
            exe_acquisition_hint()
        ));
    }
    if let Some(helper) = &paths.spawn_helper {
        if !helper.is_file() {
            return Err(format!(
                "deepseek-harness-runtime-bin is missing the node-pty spawn helper at {}. {}",
                helper.display(),
                exe_acquisition_hint()
            ));
        }
    }
    validate_download_manifest(&paths.downloads_dir.join("downloads.json"), platform)?;
    Ok(paths)
}

fn is_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Validate the lightweight download manifest carried by one platform wheel.
pub fn validate_download_manifest(path: &Path, platform: RuntimePlatform) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| format!("invalid runtime download manifest: {}", path.display()))?;
    let value: Value = dsh_prelude::serde_json::from_str(&text)
        .map_err(|_| format!("invalid runtime download manifest: {}", path.display()))?;
    let valid = value.get("target").and_then(Value::as_str) == Some(platform.manifest_target())
        && value
            .get("identity")
            .and_then(Value::as_str)
            .is_some_and(is_hex_64)
        && value
            .get("office")
            .and_then(Value::as_array)
            .is_some_and(|office| !office.is_empty())
        && value.get("pnpm").is_some_and(Value::is_object);
    if !valid {
        return Err(format!(
            "invalid runtime download manifest: {}",
            path.display()
        ));
    }
    Ok(value)
}

/// Resolve runtime carrier argv. Automatic resolution selects production exe
/// only; the dev-only node carrier must be explicitly requested.
pub fn resolve_bundled_launch_args(
    package_dir: &Path,
    platform: RuntimePlatform,
    explicit_mode: Option<&str>,
    env_mode: Option<&str>,
) -> Result<Vec<String>, String> {
    let selected = explicit_mode.or(env_mode).unwrap_or("exe");
    match selected {
        "exe" => Ok(vec![
            validate_exe_carrier(package_dir, platform)?
                .executable
                .display()
                .to_string(),
        ]),
        "node" => {
            let root = package_dir.join("runtime").join("node");
            let bootstrap = root.join("runtime-bootstrap.mjs");
            let node = root.join("dependencies").join("node").join("bin").join(
                if platform == RuntimePlatform::WinX64 {
                    "node.exe"
                } else {
                    "node"
                },
            );
            for path in [&bootstrap, &node] {
                if !path.is_file() {
                    return Err(format!(
                        "dev-only node runtime carrier is missing: {}",
                        path.display()
                    ));
                }
            }
            Ok(vec![
                node.display().to_string(),
                bootstrap.display().to_string(),
            ])
        }
        other => Err(format!(
            "unsupported DeepSeek Harness runtime mode {other:?}: expected 'exe' or 'node' (explicit argument or ${RUNTIME_MODE_ENV_VAR})"
        )),
    }
}

/// Validate primary runtime metadata and required interpreter layout.
pub fn validate_resources(root: &Path, platform: RuntimePlatform) -> Result<(), String> {
    let manifest_path = root.join("primary-runtime/runtime.json");
    let text = std::fs::read_to_string(&manifest_path).map_err(|_| {
        format!(
            "runtime authoring resources are missing: {}",
            manifest_path.display()
        )
    })?;
    let manifest: Value = dsh_prelude::serde_json::from_str(&text).map_err(|_| {
        format!(
            "runtime authoring resources have invalid metadata: {}",
            manifest_path.display()
        )
    })?;
    if manifest.get("platform").and_then(Value::as_str) != Some(platform.python_platform())
        || manifest.get("arch").and_then(Value::as_str) != Some(platform.arch())
    {
        return Err(format!(
            "runtime authoring resources do not match target {}",
            platform.tag()
        ));
    }
    let version = manifest.get("python").and_then(Value::as_str).unwrap_or("");
    let valid_version = version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    if !valid_version {
        return Err("runtime authoring resources have invalid Python version metadata".into());
    }
    if manifest
        .get("pythonPackages")
        .and_then(Value::as_object)
        .is_none_or(|packages| packages.is_empty())
    {
        return Err("runtime authoring resources have no Python distributions".into());
    }
    let python_root = root.join("primary-runtime/dependencies/python");
    let python = if platform == RuntimePlatform::WinX64 {
        python_root.join("python.exe")
    } else {
        python_root.join("bin/python3")
    };
    let minor = version
        .rsplit_once('.')
        .map(|(minor, _)| minor)
        .unwrap_or(version);
    let packages = if platform == RuntimePlatform::WinX64 {
        python_root.join("Lib/site-packages")
    } else {
        python_root.join(format!("lib/python{minor}/site-packages"))
    };
    let node_dir = root.join("primary-runtime/dependencies/node/bin");
    let node = node_dir.join(if platform == RuntimePlatform::WinX64 {
        "node.exe"
    } else {
        "node"
    });
    for path in [&python, &node] {
        if !path.is_file() {
            return Err(format!(
                "runtime authoring resource is missing: {}",
                path.display()
            ));
        }
    }
    if !packages.is_dir() {
        return Err(format!(
            "runtime Python site-packages is missing: {}",
            packages.display()
        ));
    }
    Ok(())
}

/// Cache-root validation shared by bootstrap and Python lookup.
pub fn validate_absolute_directory(value: &Path, variable: &str) -> Result<(), String> {
    if value.is_absolute() {
        Ok(())
    } else {
        Err(format!("{variable} must be an absolute directory"))
    }
}

/// Resolve explicitly downloaded Office resources; resolution never downloads.
pub fn office_launch_args(
    manifest: &Value,
    cache_root: &Path,
    office_override: Option<&Path>,
    platform: RuntimePlatform,
) -> Result<(PathBuf, PathBuf), String> {
    validate_absolute_directory(cache_root, RESOURCE_CACHE_ENV_VAR)?;
    let identity = manifest
        .get("identity")
        .and_then(Value::as_str)
        .filter(|value| is_hex_64(value))
        .ok_or_else(|| "runtime download manifest has an invalid cache identity".to_owned())?;
    let office = match office_override {
        Some(path) => {
            validate_absolute_directory(path, OFFICE_SIDECAR_ENV_VAR)?;
            path.to_path_buf()
        }
        None => {
            let office = cache_root.join(identity).join("office");
            let complete = office.join("complete");
            if !complete.is_file() {
                return Err(format!(
                    "Office download is incomplete: {}. Call deepseek_harness_runtime.download_office() first.",
                    office.display()
                ));
            }
            let recorded = std::fs::read_to_string(&complete).unwrap_or_default();
            if recorded != identity {
                return Err(format!(
                    "Office cache identity mismatch: {}",
                    office.display()
                ));
            }
            office
        }
    };
    let node = office
        .join("node/bin")
        .join(if platform == RuntimePlatform::WinX64 {
            "node.exe"
        } else {
            "node"
        });
    let cli = office.join("node_modules/@deepseek-ai/libreoffice-kit/lib/cli.js");
    for path in [&node, &cli] {
        if !path.is_file() {
            return Err(format!(
                "Office resource is missing: {}. Call deepseek_harness_runtime.download_office() first.",
                path.display()
            ));
        }
    }
    Ok((node, cli))
}

/// Runtime bootstrap routing selected before importing the Harness CLI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeBootstrapRoute {
    DownloadOffice,
    DownloadPrimary,
    WindowsAclRunner,
    PtcRuntimeNode,
    Cli,
    SelectedSubprocessRunner(String),
}

pub fn bootstrap_route(
    runtime_download: Option<&str>,
    argv1_equals_acl_runner: bool,
    ptc_runtime_node: bool,
    subprocess_runner: Option<&str>,
) -> Result<RuntimeBootstrapRoute, String> {
    if let Some(resource) = runtime_download {
        return match resource {
            "office" => Ok(RuntimeBootstrapRoute::DownloadOffice),
            "primary" => Ok(RuntimeBootstrapRoute::DownloadPrimary),
            _ => Err("DSH_RUNTIME_DOWNLOAD must select office or primary".into()),
        };
    }
    if argv1_equals_acl_runner {
        return Ok(RuntimeBootstrapRoute::WindowsAclRunner);
    }
    if ptc_runtime_node {
        return Ok(RuntimeBootstrapRoute::PtcRuntimeNode);
    }
    match subprocess_runner {
        None => Ok(RuntimeBootstrapRoute::Cli),
        Some(selection) => Ok(RuntimeBootstrapRoute::SelectedSubprocessRunner(
            selection.to_owned(),
        )),
    }
}

/// Validate the explicit-home rule of the installed Python runtime command.
pub fn explicit_dsh_home_error(home: Option<&str>) -> Option<&'static str> {
    if home.is_some_and(|value| !value.trim().is_empty()) {
        None
    } else {
        Some(
            "dsh: the Python runtime command requires an explicit DSH_HOME; it never uses ~/.dsh implicitly",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_tags_are_stable() {
        assert_eq!(RuntimePlatform::MacosArm64.tag(), "macos-arm64");
        assert_eq!(RuntimePlatform::MacosArm64.manifest_target(), "mac-arm64");
        assert_eq!(RuntimePlatform::WinX64.python_platform(), "win32");
    }

    #[test]
    fn bootstrap_download_selector_is_strict() {
        assert_eq!(
            bootstrap_route(Some("primary"), false, false, None).unwrap(),
            RuntimeBootstrapRoute::DownloadPrimary
        );
        assert!(bootstrap_route(Some("x"), false, false, None).is_err());
    }

    #[test]
    fn home_must_be_explicit() {
        assert!(explicit_dsh_home_error(None).is_some());
        assert!(explicit_dsh_home_error(Some(" ")).is_some());
        assert!(explicit_dsh_home_error(Some("/tmp/home")).is_none());
    }
}
