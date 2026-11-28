//! Packaged runtime discovery and resource-carrier validation for the SDK.

use dsh_prelude::{
    anyhow::{Context, Result, anyhow, bail, ensure},
    serde_json::{self, Value},
};
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const PACKAGE_METADATA_FILENAME: &str = "deepseek-harness-runtime.json";
pub const RUNTIME_MODE_ENV_VAR: &str = "DSH_RUNTIME_MODE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    LinuxX64,
    LinuxArm64,
    MacosX64,
    MacosArm64,
    WindowsX64,
}

impl Target {
    pub fn current() -> Result<Self> {
        Self::for_platform(std::env::consts::OS, std::env::consts::ARCH)
    }

    pub fn for_platform(os: &str, arch: &str) -> Result<Self> {
        let arch = arch.to_ascii_lowercase();
        let x64 = matches!(arch.as_str(), "x86_64" | "amd64" | "x64");
        let arm = matches!(arch.as_str(), "aarch64" | "arm64");
        match (os, x64, arm) {
            ("linux", true, _) => Ok(Self::LinuxX64),
            ("linux", _, true) => Ok(Self::LinuxArm64),
            ("macos" | "darwin", true, _) => Ok(Self::MacosX64),
            ("macos" | "darwin", _, true) => Ok(Self::MacosArm64),
            ("windows" | "win32", true, _) => Ok(Self::WindowsX64),
            _ => bail!("no bundled DeepSeek Harness SDK runtime exists for {os}/{arch}"),
        }
    }

    pub const fn tag(self) -> &'static str {
        match self {
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
            Self::MacosX64 => "macos-x64",
            Self::MacosArm64 => "macos-arm64",
            Self::WindowsX64 => "win-x64",
        }
    }

    fn download_tag(self) -> &'static str {
        match self {
            Self::MacosX64 => "mac-x64",
            Self::MacosArm64 => "mac-arm64",
            _ => self.tag(),
        }
    }

    fn executable_suffix(self) -> &'static str {
        if self == Self::WindowsX64 { ".exe" } else { "" }
    }
}

fn require_file(path: &Path, description: &str) -> Result<()> {
    let metadata = path
        .metadata()
        .with_context(|| format!("{description}: {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "{description}: {} is not a file",
        path.display()
    );
    Ok(())
}

fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}

pub struct Runtime {
    binary: PathBuf,
    resource_root: PathBuf,
    target: Target,
}

impl Runtime {
    /// Locate a production SDK wheel's native carrier. Discovery performs no downloads.
    pub fn locate(package_root: &Path, target: Target, mode: Option<&str>) -> Result<Self> {
        ensure!(
            matches!(mode, None | Some("exe")),
            "unsupported DeepSeek Harness runtime mode {mode:?}; expected 'exe'"
        );
        let package_root = fs::canonicalize(package_root)
            .with_context(|| format!("locate SDK runtime package at {}", package_root.display()))?;
        require_file(
            &package_root.join(PACKAGE_METADATA_FILENAME),
            "SDK runtime metadata is missing",
        )?;
        let base = format!("deepseek-harness-sdk-runtime-{}", target.tag());
        let dir = package_root.join("runtime");
        let binary = dir.join(format!("{base}{}", target.executable_suffix()));
        require_file(&binary, "SDK runtime executable is missing")?;
        require_file(
            &dir.join(format!("{base}-rg{}", target.executable_suffix())),
            "SDK runtime ripgrep sidecar is missing",
        )?;
        let resource_root = dir.join(target.tag());
        download_identity(&resource_root, target)?;
        Ok(Self {
            binary,
            resource_root,
            target,
        })
    }

    pub fn executable(&self) -> &Path {
        &self.binary
    }

    pub fn launch_cli(&self, args: &[OsString], home: &OsStr) -> Result<i32> {
        ensure!(
            !home.to_string_lossy().trim().is_empty(),
            "dsh: the Python runtime command requires an explicit DSH_HOME; it never uses ~/.dsh implicitly"
        );
        let mut command = Command::new(&self.binary);
        command.args(args).env("DSH_HOME", home);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            Err(command.exec()).with_context(|| format!("launch {}", self.binary.display()))
        }
        #[cfg(not(unix))]
        {
            let status = command
                .status()
                .with_context(|| format!("launch {}", self.binary.display()))?;
            Ok(status.code().unwrap_or(1))
        }
    }

    pub fn download(&self, resource: Download) -> Result<PathBuf> {
        let name = match resource {
            Download::Office => "office",
            Download::Primary => "primary",
        };
        let output = Command::new(&self.binary)
            .env("DSH_RUNTIME_DOWNLOAD", name)
            .output()
            .with_context(|| format!("start SDK runtime {name} download"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let reason = stderr.trim();
            if reason.is_empty() {
                bail!("{name} resource download failed with {}", output.status);
            }
            bail!("{reason}");
        }
        let downloaded: String = serde_json::from_slice(&output.stdout)
            .context("runtime returned an invalid resource path")?;
        let path = PathBuf::from(downloaded);
        ensure!(
            path.is_absolute(),
            "runtime returned an invalid resource path"
        );
        if resource == Download::Primary {
            validate_primary(
                path.parent()
                    .ok_or_else(|| anyhow!("runtime returned an invalid resource path"))?,
                self.target,
            )?;
        }
        Ok(path)
    }

    pub fn office_launch_args(&self, cache: &Path, sidecar: Option<&Path>) -> Result<[PathBuf; 2]> {
        let identity = download_identity(&self.resource_root, self.target)?;
        ensure!(
            cache.is_absolute(),
            "DSH_RESOURCE_CACHE must be an absolute directory"
        );
        let from_cache;
        let office = match sidecar {
            Some(path) => {
                ensure!(
                    path.is_absolute(),
                    "DSH_OFFICE_SIDECAR must be an absolute directory"
                );
                path
            }
            None => {
                from_cache = cache.join(&identity).join("office");
                let marker =
                    fs::read_to_string(from_cache.join("complete")).with_context(|| {
                        format!(
                            "Office download is incomplete: {}. Call download_office() first",
                            from_cache.display()
                        )
                    })?;
                ensure!(
                    marker == identity,
                    "Office cache identity mismatch: {}",
                    from_cache.display()
                );
                &from_cache
            }
        };
        let node = office
            .join("node/bin")
            .join(format!("node{}", self.target.executable_suffix()));
        let cli = office.join("node_modules/@deepseek-ai/libreoffice-kit/lib/cli.js");
        for path in [&node, &cli] {
            require_file(path, "Office resource is missing")?;
        }
        Ok([node, cli])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Download {
    Office,
    Primary,
}

pub fn download_identity(root: &Path, target: Target) -> Result<String> {
    let path = root.join("downloads.json");
    let manifest = read_json(&path)?;
    let identity = manifest["identity"].as_str().filter(|identity| {
        identity.len() == 64
            && identity
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    });
    let invalid = || anyhow!("invalid runtime download manifest: {}", path.display());
    let identity = identity.ok_or_else(invalid)?;
    ensure!(
        manifest["target"] == target.download_tag()
            && manifest["office"]
                .as_array()
                .is_some_and(|office| !office.is_empty())
            && manifest["pnpm"].is_object(),
        invalid()
    );
    Ok(identity.to_owned())
}

pub fn validate_primary(root: &Path, target: Target) -> Result<()> {
    let runtime = root.join("primary-runtime");
    let manifest = read_json(&runtime.join("runtime.json"))?;
    let (platform, arch) = target.tag().rsplit_once('-').expect("paired target");
    let platform = match platform {
        "macos" => "darwin",
        "win" => "win32",
        platform => platform,
    };
    ensure!(
        manifest["platform"] == platform && manifest["arch"] == arch,
        "runtime authoring resources do not match target {}",
        target.tag()
    );
    let version = manifest["python"]
        .as_str()
        .filter(|version| {
            version.split('.').count() == 3
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
        .ok_or_else(|| {
            anyhow!("runtime authoring resources have invalid Python version metadata")
        })?;
    ensure!(
        manifest["pythonPackages"]
            .as_object()
            .is_some_and(|packages| !packages.is_empty()),
        "runtime authoring resources have no Python distributions"
    );
    let dependencies = runtime.join("dependencies");
    let windows = target == Target::WindowsX64;
    let python_dir = dependencies.join("python");
    let (python, packages) = if windows {
        (
            python_dir.join("python.exe"),
            python_dir.join("Lib/site-packages"),
        )
    } else {
        let series = version
            .rsplit_once('.')
            .expect("validated Python version")
            .0;
        (
            python_dir.join("bin/python3"),
            python_dir.join(format!("lib/python{series}/site-packages")),
        )
    };
    let node = dependencies
        .join("node/bin")
        .join(format!("node{}", target.executable_suffix()));
    for path in [&python, &node] {
        require_file(path, "runtime authoring resource is missing")?;
        #[cfg(unix)]
        if !windows {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                path.metadata()?.permissions().mode() & 0o100 != 0,
                "runtime interpreter lost its executable bit: {}",
                path.display()
            );
        }
    }
    ensure!(
        packages.is_dir(),
        "runtime Python site-packages is missing: {}",
        packages.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn target_carrier_validates_manifest_and_resolves_only_installed_resources() {
        let temp = tempfile::tempdir().unwrap();
        let target = Target::MacosArm64;
        let identity = "a".repeat(64);
        let root = temp.path();
        let resources = root.join("runtime/macos-arm64");
        fs::create_dir_all(&resources).unwrap();
        fs::write(root.join(PACKAGE_METADATA_FILENAME), "{}").unwrap();
        for name in [
            "deepseek-harness-sdk-runtime-macos-arm64",
            "deepseek-harness-sdk-runtime-macos-arm64-rg",
        ] {
            fs::write(root.join("runtime").join(name), "").unwrap();
        }
        fs::write(
            resources.join("downloads.json"),
            json!({
                "target": "mac-arm64", "identity": identity, "office": [{}], "pnpm": {},
            })
            .to_string(),
        )
        .unwrap();
        let found = Runtime::locate(root, target, None).unwrap();
        assert!(
            found
                .executable()
                .ends_with("deepseek-harness-sdk-runtime-macos-arm64")
        );
        assert!(Runtime::locate(root, Target::WindowsX64, None).is_err());
        assert!(found.office_launch_args(root, None).is_err());
        let office = root.join(identity).join("office");
        for file in [
            "node/bin/node",
            "node_modules/@deepseek-ai/libreoffice-kit/lib/cli.js",
        ] {
            let path = office.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "").unwrap();
        }
        fs::write(
            office.join("complete"),
            office
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .as_encoded_bytes(),
        )
        .unwrap();
        let [node, cli] = found.office_launch_args(root, None).unwrap();
        assert!(node.is_file() && cli.is_file());
    }
}

pub mod resolution;

pub use resolution::{
    ExeCarrierPaths,
    OFFICE_SIDECAR_ENV_VAR,
    RESOURCE_CACHE_ENV_VAR,
    RUNTIME_DOWNLOAD_ENV_VAR,
    RuntimeBootstrapRoute,
    RuntimePlatform,
    SUBPROCESS_RUNNER_ENV_VAR,
    bootstrap_route,
    exe_acquisition_hint,
    exe_carrier_paths,
    explicit_dsh_home_error,
    office_launch_args,
    resolve_bundled_launch_args,
    validate_absolute_directory,
    validate_download_manifest,
    validate_exe_carrier,
    validate_resources,
};
