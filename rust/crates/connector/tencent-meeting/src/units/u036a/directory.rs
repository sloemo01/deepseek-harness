//! Managed tmeet executable location.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// The name tmeet's guides run it by.
pub const PROGRAM: &str = "tmeet";

/// Error raised while locating the managed executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryError {
    message: String,
}

impl DirectoryError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DirectoryError {}

/// Name the executable file a `binDir` holds.
pub fn executable_file_name(platform: &str) -> String {
    if platform == "win32" {
        format!("{PROGRAM}.exe")
    } else {
        PROGRAM.to_owned()
    }
}

fn platform_executable_name(platform: &str, arch: &str) -> Option<&'static str> {
    match (platform, arch) {
        ("darwin", "arm64") => Some("tmeet-macOS-AppleSilicon"),
        ("darwin", "x64") => Some("tmeet-macOS-Intel"),
        ("linux", "arm64") => Some("tmeet-Linux-ARM64"),
        ("linux", "x64") => Some("tmeet-Linux-x86_64"),
        ("win32", "x64") => Some("tmeet-Windows-x86_64.exe"),
        _ => None,
    }
}

fn node_platform(os: &str) -> &str {
    match os {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

fn node_arch(arch: &str) -> &str {
    match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// The Host platform name in Node.js terminology.
pub fn host_platform() -> &'static str {
    node_platform(std::env::consts::OS)
}

/// The Host architecture name in Node.js terminology.
pub fn host_arch() -> &'static str {
    node_arch(std::env::consts::ARCH)
}

fn executable_bit_set(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        true
    }
}

/// Require one path to name an executable file, with the source package's exact remedy text.
pub fn require_executable(program: &Path, remedy: &str) -> Result<(), DirectoryError> {
    let executable = fs::metadata(program)
        .map(|metadata| metadata.is_file() && executable_bit_set(&metadata))
        .unwrap_or(false);
    if executable {
        return Ok(());
    }
    Err(DirectoryError::new(format!(
        "tencent-meeting: {} is not executable; {remedy}",
        program.display()
    )))
}

/// Resolve the packaged `@tencentcloud/tmeet` root when a Node-compatible copy is present.
pub fn packaged_tmeet_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest.ancestors() {
        let candidate = ancestor
            .join("node_modules")
            .join("@tencentcloud")
            .join("tmeet");
        if candidate.join("package.json").is_file() {
            return candidate;
        }
    }
    manifest
        .join("node_modules")
        .join("@tencentcloud")
        .join("tmeet")
}

/// Locate the platform executable inside one `@tencentcloud/tmeet` package root.
pub fn platform_executable_for(
    package_root: &Path,
    platform: &str,
    arch: &str,
) -> Result<PathBuf, DirectoryError> {
    let Some(executable) = platform_executable_name(platform, arch) else {
        return Err(DirectoryError::new(format!(
            "tencent-meeting: @tencentcloud/tmeet has no executable for {platform}-{arch}; set binDir"
        )));
    };
    Ok(package_root.join("dist").join(executable))
}

/// Locate the installed platform executable for this Host.
pub fn platform_executable() -> Result<PathBuf, DirectoryError> {
    platform_executable_for(&packaged_tmeet_root(), host_platform(), host_arch())
}

/// Locate the managed executable using explicit platform and package-root values.
pub fn resolve_cli_executable_for(
    bin_dir: Option<&str>,
    package_root: &Path,
    platform: &str,
    arch: &str,
) -> Result<PathBuf, DirectoryError> {
    if let Some(bin_dir) = bin_dir {
        let file = executable_file_name(platform);
        let executable = Path::new(bin_dir).join(file);
        require_executable(
            &executable,
            &format!(
                "set binDir to a directory containing an executable {}",
                executable_file_name(platform)
            ),
        )?;
        return Ok(executable);
    }
    let executable = platform_executable_for(package_root, platform, arch)?;
    require_executable(&executable, "reinstall the plugin or set binDir")?;
    Ok(executable)
}

/// Locate the managed executable for this Host.
pub fn resolve_cli_executable(bin_dir: Option<&str>) -> Result<PathBuf, DirectoryError> {
    resolve_cli_executable_for(
        bin_dir,
        &packaged_tmeet_root(),
        host_platform(),
        host_arch(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn names_windows_executable_only_on_windows() {
        assert_eq!(executable_file_name("win32"), "tmeet.exe");
        assert_eq!(executable_file_name("darwin"), "tmeet");
        assert_eq!(executable_file_name("linux"), "tmeet");
    }

    #[test]
    fn maps_exact_packaged_platform_executable_names() {
        let root = Path::new("/pkg");
        assert_eq!(
            platform_executable_for(root, "darwin", "arm64").unwrap(),
            Path::new("/pkg/dist/tmeet-macOS-AppleSilicon")
        );
        assert_eq!(
            platform_executable_for(root, "linux", "x64").unwrap(),
            Path::new("/pkg/dist/tmeet-Linux-x86_64")
        );
        assert_eq!(
            platform_executable_for(root, "linux", "fixture-arch")
                .unwrap_err()
                .message(),
            "tencent-meeting: @tencentcloud/tmeet has no executable for linux-fixture-arch; set binDir"
        );
    }

    #[cfg(unix)]
    #[test]
    fn override_requires_an_executable_file() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "dsh-tencent-meeting-rust-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let program = root.join("tmeet");
        fs::File::create(&program).unwrap().write_all(b"").unwrap();
        let bin = root.to_str().unwrap().to_owned();
        assert!(resolve_cli_executable(Some(&bin)).is_err());
        let mut permissions = fs::metadata(&program).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&program, permissions).unwrap();
        assert_eq!(resolve_cli_executable(Some(&bin)).unwrap(), program);
        let _ = fs::remove_dir_all(&root);
    }
}
