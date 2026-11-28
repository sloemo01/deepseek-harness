//! Source-checkout compilation and installed Windows helper resolution.

use std::path::{Path, PathBuf};

use dsh_prelude::serde_json;

/// Architectures supported by the Windows helper payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeArchitecture {
    Arm64,
    X64,
}

impl NativeArchitecture {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Arm64 => "arm64",
            Self::X64 => "x64",
        }
    }
}

/// Validate the native Windows runtime host.
///
/// Exact port of `nativeHostArchitecture`: only native Windows on x64 or ARM64 is a
/// valid helper host; WSL preparation resolves the Windows architecture separately.
pub fn native_host_architecture(
    platform: &str,
    architecture: &str,
) -> Result<NativeArchitecture, crate::units::u079a::error::NativeError> {
    if platform != "win32" || (architecture != "arm64" && architecture != "x64") {
        return Err(crate::units::u079a::error::NativeError::new(
            "UNSUPPORTED",
            "The Windows Computer Use provider requires Windows on x64 or ARM64",
        ));
    }
    Ok(if architecture == "arm64" {
        NativeArchitecture::Arm64
    } else {
        NativeArchitecture::X64
    })
}

/// Rewrite an Electron `app.asar` path segment to its unpacked payload directory,
/// matching `packageRoot.replace(/([\\/])app\.asar(?=[\\/])/u, '$1app.asar.unpacked')`.
fn unpack_asar(root: &str) -> String {
    for separator in ['/', '\\'] {
        let needle = format!("{separator}app.asar{separator}");
        if let Some(index) = root.find(&needle) {
            let mut rewritten = String::with_capacity(root.len() + ".unpacked".len());
            rewritten.push_str(&root[..index + 1]);
            rewritten.push_str("app.asar.unpacked");
            rewritten.push_str(&root[index + needle.len() - 1..]);
            return rewritten;
        }
    }
    root.to_string()
}

/// Locate an installed package's helper, using Electron's unpacked payload when applicable.
///
/// Installed-package paths are placeholders until the Windows package layout is finalized,
/// exactly as in the TypeScript source.
pub fn native_executable_path(package_root: &str, architecture: NativeArchitecture) -> PathBuf {
    let root = unpack_asar(package_root);
    Path::new(&root)
        .join("native")
        .join("bin")
        .join(format!("win-{}", architecture.as_str()))
        .join("dsh-cua-windows.exe")
}

/// The `dotnet publish` argv for a source checkout build, in exact oracle order.
pub fn publish_argv(package_root: &Path, architecture: NativeArchitecture) -> Vec<String> {
    let native_root = package_root.join("native");
    let runtime = format!("win-{}", architecture.as_str());
    vec![
        "dotnet".to_string(),
        "publish".to_string(),
        native_root
            .join("entry")
            .join("CuaWindows.csproj")
            .to_string_lossy()
            .into_owned(),
        "--configuration".to_string(),
        "Release".to_string(),
        "--runtime".to_string(),
        runtime.clone(),
        "--self-contained".to_string(),
        "true".to_string(),
        "--output".to_string(),
        native_root
            .join("bin")
            .join(&runtime)
            .to_string_lossy()
            .into_owned(),
        "-p:EnableWindowsTargeting=true".to_string(),
    ]
}

/// Compiler lock target shared across outputs writing the same intermediate build files.
pub fn compiler_lock_path(package_root: &Path) -> PathBuf {
    package_root.join("native").join(".build").join("compiler")
}

/// Published executable resolved after a successful source build.
pub fn built_executable_path(package_root: &Path, architecture: NativeArchitecture) -> PathBuf {
    package_root
        .join("native")
        .join("bin")
        .join(format!("win-{}", architecture.as_str()))
        .join("dsh-cua-windows.exe")
}

/// Recognize a declared package directory inside a DSH source checkout.
///
/// Exact port of `sourceNativePackage` specialized to the Windows provider directory:
/// the package root must resolve to `<root>/packages/experimental/cua-windows` and the
/// checkout root manifest must be named `@deepseek-ai/dsh-root`. A missing manifest is
/// not a source checkout; other read failures propagate.
pub fn source_native_package(package_root: &Path) -> std::io::Result<bool> {
    let directory = Path::new("packages")
        .join("experimental")
        .join("cua-windows");
    let root = package_root.join("..").join("..").join("..");
    // Compare the joined lexical path the way Node's `join(root, directory) !== packageRoot`
    // does after resolution: both sides are normalized before comparison.
    let normalized_root = normalize_path(&root);
    if normalized_root.join(&directory) != normalize_path(package_root) {
        return Ok(false);
    }
    let manifest = normalized_root.join("package.json");
    let contents = match std::fs::read_to_string(&manifest) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let parsed: serde_json::Value = match serde_json::from_str(&contents) {
        Ok(parsed) => parsed,
        Err(error) => {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, error));
        }
    };
    Ok(parsed
        .as_object()
        .and_then(|manifest| manifest.get("name"))
        .and_then(serde_json::Value::as_str)
        == Some("@deepseek-ai/dsh-root"))
}

/// Lexically normalize a path without touching the filesystem, resolving `.` and `..`
/// components the way Node's `path.resolve` does.
fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Whether preparation compiles from source or resolves the installed payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationMode {
    /// Build with `dotnet publish` under the shared compiler lock.
    SourceBuild,
    /// Resolve the prebuilt payload; missing executables fail without fallback.
    Installed,
}

/// Decide preparation behavior exactly as `prepareNativeExecutable`:
/// source checkouts compile even when output exists; installed packages never compile.
pub fn preparation_mode(package_root: &Path) -> std::io::Result<PreparationMode> {
    if source_native_package(package_root)? {
        Ok(PreparationMode::SourceBuild)
    } else {
        Ok(PreparationMode::Installed)
    }
}

/// Error text when the compiler exits unsuccessfully, matching `compileNative`.
pub fn preparation_failure_message(
    exit_code: Option<i32>,
    signal: Option<&str>,
    stdout: &str,
    stderr: &str,
) -> String {
    let diagnostics = format!("{stdout}{stderr}");
    let code = exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "null".to_string());
    let signal = signal.unwrap_or("null");
    format!("Computer Use native preparation failed ({code}, {signal}): {diagnostics}")
}

/// Error text when the managed compiler process range is not released.
pub const PROCESS_RANGE_NOT_RELEASED: &str =
    "Computer use preparation did not release its managed process range";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_windows_x64_and_arm64() {
        assert_eq!(
            native_host_architecture("win32", "x64").unwrap(),
            NativeArchitecture::X64
        );
        assert_eq!(
            native_host_architecture("win32", "arm64").unwrap(),
            NativeArchitecture::Arm64
        );
    }

    #[test]
    fn rejects_unsupported_hosts_with_the_exact_message() {
        for (platform, arch) in [("darwin", "arm64"), ("linux", "x64"), ("win32", "ia32")] {
            let error = native_host_architecture(platform, arch).unwrap_err();
            assert!(
                error.message.contains("requires Windows"),
                "{}",
                error.message
            );
        }
    }

    #[test]
    fn installed_path_rewrites_asar_segments() {
        let path = native_executable_path(
            "/opt/dsh/resources/app.asar/node_modules/@deepseek-ai/dsh-cua-windows",
            NativeArchitecture::X64,
        );
        assert!(
            path.to_string_lossy()
                .contains("app.asar.unpacked/node_modules"),
            "{}",
            path.display()
        );
        assert!(
            path.to_string_lossy()
                .ends_with("native/bin/win-x64/dsh-cua-windows.exe")
        );
    }

    #[test]
    fn installed_path_rewrites_backslash_asar_segments() {
        let path = native_executable_path(
            "C:\\\\app.asar\\\\node_modules\\\\@deepseek-ai\\\\dsh-cua-windows",
            NativeArchitecture::Arm64,
        );
        assert!(path.to_string_lossy().contains("app.asar.unpacked"));
    }

    #[test]
    fn plain_package_paths_are_not_rewritten() {
        let path = native_executable_path(
            "/opt/dsh/node_modules/dsh-cua-windows",
            NativeArchitecture::X64,
        );
        assert!(!path.to_string_lossy().contains("unpacked"));
    }

    #[test]
    fn publish_argv_matches_the_oracle_order() {
        let root = Path::new("/checkout/packages/experimental/cua-windows");
        let argv = publish_argv(root, NativeArchitecture::Arm64);
        assert_eq!(
            argv,
            vec![
                "dotnet",
                "publish",
                "/checkout/packages/experimental/cua-windows/native/entry/CuaWindows.csproj",
                "--configuration",
                "Release",
                "--runtime",
                "win-arm64",
                "--self-contained",
                "true",
                "--output",
                "/checkout/packages/experimental/cua-windows/native/bin/win-arm64",
                "-p:EnableWindowsTargeting=true",
            ]
        );
    }

    #[test]
    fn failure_message_concatenates_diagnostics_in_order() {
        assert_eq!(
            preparation_failure_message(Some(1), None, "out", "err"),
            "Computer Use native preparation failed (1, null): outerr"
        );
    }

    #[test]
    fn source_checkout_detection_requires_the_root_manifest() {
        let temp = std::env::temp_dir().join(format!("cua-source-detect-{}", std::process::id()));
        let package_root = temp
            .join("packages")
            .join("experimental")
            .join("cua-windows");
        std::fs::create_dir_all(&package_root).unwrap();
        assert!(!source_native_package(&package_root).unwrap());
        std::fs::write(
            temp.join("package.json"),
            r#"{"name":"@deepseek-ai/dsh-root"}"#,
        )
        .unwrap();
        assert!(source_native_package(&package_root).unwrap());
        std::fs::remove_dir_all(&temp).ok();
    }
}
