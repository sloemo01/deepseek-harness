//! Managed lark-cli location and the JSON output of its commands.

use super::FeishuError;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The name lark-cli's guides run it by.
pub const PROGRAM: &str = "lark-cli";

/// npm package that supplies the managed CLI in the TypeScript distribution.
pub const MANAGED_PACKAGE: &str = "@larksuite/cli";

/// Exact package version pinned by `@deepseek-ai/dsh-feishu` 0.2.3-alpha.2.
pub const MANAGED_PACKAGE_VERSION: &str = "1.0.97";

/// Name the executable file as `@larksuite/cli` installs it.
///
/// The platform string is the Node platform name used by the oracle; only
/// `win32` receives the `.exe` suffix.
pub fn executable_file_name(platform: &str) -> String {
    if platform == "win32" {
        format!("{PROGRAM}.exe")
    } else {
        PROGRAM.to_string()
    }
}

/// Native packaging facade for the TypeScript `import.meta.resolve` lookup.
///
/// The TypeScript plugin resolves the installed `@larksuite/cli` package relative
/// to its own module. The native application owns the equivalent resource layout;
/// until that packaging seam lands, this function uses the conventional sibling
/// locations of the current executable and then the development checkout layout.
/// `resolve_cli_executable_with_default` is the exact resolution primitive once
/// the integration supplies the package bin directory.
pub fn default_managed_bin_dir() -> PathBuf {
    let package_bin = Path::new("@larksuite").join("cli").join("bin");
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            for root in [directory.join("resources"), directory.join("node_modules")] {
                let candidate = root.join(&package_bin);
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }
    Path::new("node_modules").join(package_bin)
}

/// Locate the managed executable using an explicitly supplied managed-package
/// bin directory when `bin_dir` is absent.
pub fn resolve_cli_executable_with_default(
    bin_dir: Option<&Path>,
    default_bin_dir: &Path,
    platform: &str,
) -> Result<PathBuf, FeishuError> {
    let program = bin_dir
        .unwrap_or(default_bin_dir)
        .join(executable_file_name(platform));
    if !is_executable(&program) {
        return Err(FeishuError::new(format!(
            "feishu: {} is not executable; approve the @larksuite/cli install script or set binDir",
            program.display()
        )));
    }
    Ok(program)
}

/// Locate the managed executable.
///
/// This is the native analogue of the TypeScript function. `bin_dir` is the
/// absolute override; when omitted, [`default_managed_bin_dir`] stands in for
/// the installed `@larksuite/cli` package until the packaging lane provides its
/// concrete resource root.
pub fn resolve_cli_executable(bin_dir: Option<&Path>) -> Result<PathBuf, FeishuError> {
    let platform = if cfg!(windows) {
        "win32"
    } else {
        std::env::consts::OS
    };
    resolve_cli_executable_with_default(bin_dir, &default_managed_bin_dir(), platform)
}

#[cfg(unix)]
fn is_executable(program: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(program) = std::ffi::CString::new(program.as_os_str().as_bytes()) else {
        return false;
    };
    // Node's `accessSync(program, constants.X_OK)` is the platform `access`
    // check; testing permission bits would miss ACLs and credential semantics.
    unsafe { libc::access(program.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(not(unix))]
fn is_executable(program: &Path) -> bool {
    std::fs::metadata(program).is_ok()
}

/// Parse one command's JSON output.
///
/// The error names the native command line exactly as the TypeScript helper does
/// and deliberately omits the output, which may contain credentials.
pub fn parse_json(args: &[&str], output: &str) -> Result<Value, FeishuError> {
    serde_json::from_str(output).map_err(|_| {
        let command = std::iter::once(PROGRAM)
            .chain(args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        FeishuError::new(format!("{command} returned invalid JSON"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, set_permissions, write};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn names_the_executable_file_with_exe_on_windows_only() {
        assert_eq!(executable_file_name("win32"), "lark-cli.exe");
        assert_eq!(executable_file_name("darwin"), "lark-cli");
    }

    #[cfg(unix)]
    #[test]
    fn accepts_a_configured_directory_and_names_the_missing_executable() {
        let root = std::env::temp_dir().join(format!("dsh-feishu-cli-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        create_dir_all(&root).unwrap();
        let file = root.join(executable_file_name(std::env::consts::OS));
        write(&file, b"").unwrap();
        set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            resolve_cli_executable_with_default(
                Some(&root),
                Path::new("/missing"),
                std::env::consts::OS
            )
            .unwrap(),
            file
        );
        set_permissions(
            root.join(executable_file_name(std::env::consts::OS)),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let error = resolve_cli_executable_with_default(
            Some(&root),
            Path::new("/missing"),
            std::env::consts::OS,
        )
        .unwrap_err();
        assert!(error.message().contains(
            "is not executable; approve the @larksuite/cli install script or set binDir"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_json_and_names_the_command_whose_output_is_not_json() {
        assert_eq!(
            parse_json(&["auth", "status"], "{\"ok\":false}").unwrap(),
            serde_json::json!({"ok": false})
        );
        assert_eq!(
            parse_json(&["auth", "status"], "").unwrap_err().message(),
            "lark-cli auth status returned invalid JSON"
        );
    }
}
