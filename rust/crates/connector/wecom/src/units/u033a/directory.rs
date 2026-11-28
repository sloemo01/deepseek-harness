//! Managed `wecom-cli` location.
//!
//! The TypeScript plugin resolves the platform binary package installed by
//! `@wecom/cli` through Node's module resolver. The native implementation keeps
//! the same external contract without invoking Node: it understands the npm and
//! pnpm layouts that install `@wecom/cli-<platform>-<arch>` and validates the
//! executable before registration.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// The name wecom-cli's guides and scripts run it by.
pub const PROGRAM: &str = "wecom-cli";

/// Name the executable file as the platform package installs it.
pub fn executable_file_name(platform: &str) -> String {
    if platform == "win32" {
        format!("{PROGRAM}.exe")
    } else {
        PROGRAM.to_owned()
    }
}

/// Node's `process.platform` spelling for the current target.
pub fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// Node's `process.arch` spelling for the current target.
pub fn node_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    }
}

/// Name of the platform package `@wecom/cli` selects on this host.
pub fn platform_package_name() -> String {
    platform_package_name_for(node_platform(), node_arch())
}

pub fn platform_package_name_for(platform: &str, arch: &str) -> String {
    format!("@wecom/cli-{platform}-{arch}")
}

/// Error produced while locating or validating the managed executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryError {
    message: String,
}

impl DirectoryError {
    fn new(message: impl Into<String>) -> Self {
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

fn ancestors_of(path: PathBuf) -> Vec<PathBuf> {
    path.ancestors().map(Path::to_path_buf).collect()
}

fn default_search_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            roots.extend(ancestors_of(directory.to_path_buf()));
        }
    }
    if let Ok(directory) = std::env::current_dir() {
        roots.extend(ancestors_of(directory));
    }
    roots.sort();
    roots.dedup();
    roots
}

fn direct_package_bin(root: &Path, package: &str) -> PathBuf {
    root.join("node_modules").join(package).join("bin")
}

fn nested_package_bin(root: &Path, package: &str) -> PathBuf {
    root.join("node_modules")
        .join("@wecom/cli")
        .join("node_modules")
        .join(package)
        .join("bin")
}

fn pnpm_package_bins(root: &Path, package: &str) -> Vec<PathBuf> {
    let encoded = package.replace('/', "+");
    let pnpm = root.join("node_modules").join(".pnpm");
    let Ok(entries) = fs::read_dir(pnpm) else {
        return Vec::new();
    };
    let mut bins = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            name.starts_with(&format!("{encoded}@"))
                .then(|| entry.path().join("node_modules").join(package).join("bin"))
        })
        .collect::<Vec<_>>();
    bins.sort();
    bins
}

/// Locate the platform package's `bin` directory beneath explicit module roots.
/// A root is any directory whose descendant may contain `node_modules`.
pub fn platform_directory_in_roots(roots: &[PathBuf]) -> Result<PathBuf, DirectoryError> {
    let package = platform_package_name();
    platform_directory_in_roots_for(roots, &package)
        .ok_or_else(|| missing_platform_package(&package))
}

/// Locate a named platform package's `bin` directory beneath explicit module roots.
pub fn platform_directory_in_roots_for(roots: &[PathBuf], package: &str) -> Option<PathBuf> {
    for root in roots {
        for candidate in [
            direct_package_bin(root, package),
            nested_package_bin(root, package),
        ]
        .into_iter()
        .chain(pnpm_package_bins(root, package))
        {
            if candidate
                .parent()
                .is_some_and(|package_root| package_root.join("package.json").is_file())
            {
                return Some(candidate);
            }
        }
    }
    None
}

fn missing_platform_package(package: &str) -> DirectoryError {
    DirectoryError::new(format!(
        "wecom: {package} is not installed; @wecom/cli has no binary for this platform, or set binDir"
    ))
}

/// Locate the platform package's `bin` directory as the plugin installation
/// lays it out. The search anchors are the current executable and working
/// directory, mirroring module resolution upward through installation roots.
pub fn platform_directory() -> Result<PathBuf, DirectoryError> {
    platform_directory_in_roots(&default_search_roots())
}

fn executable_accessible(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Validate and return the executable path in one explicit binary directory.
pub fn resolve_cli_executable_in(bin_dir: &Path) -> Result<PathBuf, DirectoryError> {
    let program = bin_dir.join(executable_file_name(node_platform()));
    if !executable_accessible(&program) {
        return Err(DirectoryError::new(format!(
            "wecom: {} is not executable; reinstall the plugin or set binDir",
            program.display()
        )));
    }
    Ok(program)
}

/// Validate and return the executable path using explicit module-resolution roots.
pub fn resolve_cli_executable_with_roots(
    bin_dir: Option<&Path>,
    roots: &[PathBuf],
) -> Result<PathBuf, DirectoryError> {
    let directory = match bin_dir {
        Some(directory) => directory.to_path_buf(),
        None => platform_directory_in_roots(roots)?,
    };
    resolve_cli_executable_in(&directory)
}

/// Locate the managed executable.
///
/// `bin_dir` is an absolute override; when absent, the resolver uses the `bin`
/// directory of the installed `@wecom/cli-<platform>-<arch>` package. The
/// error messages intentionally match the TypeScript plugin verbatim.
pub fn resolve_cli_executable(bin_dir: Option<&Path>) -> Result<PathBuf, DirectoryError> {
    resolve_cli_executable_with_roots(bin_dir, &default_search_roots())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let id = NEXT.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir()
                .join(format!("dsh-wecom-rust-test-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_executable(path: &Path) {
        fs::write(path, "").expect("write executable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(path).expect("metadata").permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(path, permissions).expect("chmod");
        }
    }

    #[test]
    fn names_the_executable_with_exe_on_windows_only() {
        assert_eq!(executable_file_name("win32"), "wecom-cli.exe");
        assert_eq!(executable_file_name("darwin"), "wecom-cli");
    }

    #[test]
    fn accepts_a_configured_directory_and_reports_a_missing_executable() {
        let temp = TempDir::new();
        let program = temp.0.join(executable_file_name(node_platform()));
        make_executable(&program);
        assert_eq!(
            resolve_cli_executable_in(&temp.0).expect("resolve"),
            program
        );
        fs::remove_file(&program).expect("remove executable");
        let error = resolve_cli_executable_in(&temp.0).expect_err("failure");
        assert_eq!(
            error.message(),
            format!(
                "wecom: {} is not executable; reinstall the plugin or set binDir",
                temp.0.join(executable_file_name(node_platform())).display()
            )
        );
    }

    #[test]
    fn names_a_missing_platform_package_with_the_remedy() {
        let temp = TempDir::new();
        let error = platform_directory_in_roots(&[temp.0.clone()]).expect_err("missing");
        assert_eq!(
            error.message(),
            format!(
                "wecom: {} is not installed; @wecom/cli has no binary for this platform, or set binDir",
                platform_package_name()
            )
        );
    }

    #[test]
    fn resolves_a_pnpm_platform_package_without_invoking_node() {
        let temp = TempDir::new();
        let package = platform_package_name();
        let encoded = package.replace('/', "+");
        let bin = temp
            .0
            .join("node_modules")
            .join(".pnpm")
            .join(format!("{encoded}@1.3.4"))
            .join("node_modules")
            .join(&package)
            .join("bin");
        fs::create_dir_all(&bin).expect("create bin");
        fs::write(bin.parent().expect("package").join("package.json"), "{}").expect("package json");
        assert_eq!(
            platform_directory_in_roots_for(&[temp.0.clone()], &package),
            Some(bin)
        );
    }
}
