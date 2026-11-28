//! Fixed-target Desktop release packaging decisions.
//!
//! Port of the testable contract in `apps/desktop/scripts/package-target.ts`: environment
//! scrubbing, target/host validation, invocation parsing, builder arguments, release-record
//! writing, and the subprocess plan. Signing/notarization/keychain side effects are explicit
//! facade operations for the packaging adapter; this module never hides credential policy.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub type PackageEnvironment = BTreeMap<String, String>;

const WINDOWS_SIGNING_ENV_PREFIX: &str = "DSH_DESKTOP_WINDOWS_";
const WINDOWS_SIGNING_ENV_NAMES: [&str; 6] = [
    "DSH_DESKTOP_WINDOWS_CER_FILE",
    "DSH_DESKTOP_WINDOWS_KEY_CONTAINER",
    "DSH_DESKTOP_WINDOWS_SIGNTOOL",
    "DSH_DESKTOP_WINDOWS_TOKEN_PIN",
    "DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_DIR",
    "DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_CONCURRENCY",
];
const DESKTOP_UPLOAD_CREDENTIAL_ENV_NAMES: [&str; 4] = [
    "DOWNLOAD_TEST_COS_SECRET_ID",
    "DOWNLOAD_TEST_COS_SECRET_KEY",
    "DOWNLOAD_PROD_COS_SECRET_ID",
    "DOWNLOAD_PROD_COS_SECRET_KEY",
];
pub const AUTOMATIC_BUILD_VERSION: &str = "auto";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopPackageTargetName {
    MacArm64,
    MacX64,
    WinX64,
}

impl DesktopPackageTargetName {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacArm64 => "mac-arm64",
            Self::MacX64 => "mac-x64",
            Self::WinX64 => "win-x64",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopPackageTarget {
    pub name: DesktopPackageTargetName,
    pub platform: &'static str,
    pub arch: &'static str,
    pub builder_platform: &'static str,
    pub builder_arch: &'static str,
}

const MAC_ARM64: DesktopPackageTarget = DesktopPackageTarget {
    name: DesktopPackageTargetName::MacArm64,
    platform: "darwin",
    arch: "arm64",
    builder_platform: "--mac",
    builder_arch: "--arm64",
};
const MAC_X64: DesktopPackageTarget = DesktopPackageTarget {
    name: DesktopPackageTargetName::MacX64,
    platform: "darwin",
    arch: "x64",
    builder_platform: "--mac",
    builder_arch: "--x64",
};
const WIN_X64: DesktopPackageTarget = DesktopPackageTarget {
    name: DesktopPackageTargetName::WinX64,
    platform: "win32",
    arch: "x64",
    builder_platform: "--win",
    builder_arch: "--x64",
};

fn target_by_name(name: &str) -> Option<DesktopPackageTarget> {
    match name {
        "mac-arm64" => Some(MAC_ARM64),
        "mac-x64" => Some(MAC_X64),
        "win-x64" => Some(WIN_X64),
        _ => None,
    }
}

pub fn without_windows_signing_environment(environment: &PackageEnvironment) -> PackageEnvironment {
    environment
        .iter()
        .filter(|(name, _)| !name.starts_with(WINDOWS_SIGNING_ENV_PREFIX))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn signing_credential_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("CSC_")
        || upper.starts_with("WIN_CSC_")
        || upper.starts_with("APPLE_")
        || upper.starts_with("DSH_DESKTOP_MACOS_SIGNING_")
        || upper == "DSH_DESKTOP_MACOS_TEAM_ID"
}

/// Select signing mode and strip unsigned-build credentials for packaging subprocesses.
pub fn desktop_electron_builder_environment(
    environment: &PackageEnvironment,
    unsigned: bool,
) -> PackageEnvironment {
    let mut selected = environment.clone();
    selected.insert(
        "DSH_DESKTOP_UNSIGNED".into(),
        if unsigned { "1".into() } else { "0".into() },
    );
    if environment
        .get("DSH_DESKTOP_TARGET_PLATFORM")
        .is_some_and(|value| value == "win32")
    {
        selected.insert("ELECTRON_BUILDER_7Z_FILTER".into(), "BCJ".into());
    }
    if !unsigned {
        return selected;
    }
    let mut scrubbed: PackageEnvironment = without_windows_signing_environment(&selected)
        .into_iter()
        .filter(|(name, _)| !signing_credential_name(name))
        .collect();
    scrubbed.insert("CSC_IDENTITY_AUTO_DISCOVERY".into(), "false".into());
    scrubbed.insert("DSH_DESKTOP_UNSIGNED".into(), "1".into());
    scrubbed
}

pub fn without_desktop_upload_credentials(environment: &PackageEnvironment) -> PackageEnvironment {
    environment
        .iter()
        .filter(|(name, _)| !DESKTOP_UPLOAD_CREDENTIAL_ENV_NAMES.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

pub fn package_version(path: impl AsRef<Path>, label: &str) -> Result<String, String> {
    let raw = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let manifest: dsh_prelude::serde_json::Value =
        dsh_prelude::serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    match manifest.get("version").and_then(|value| value.as_str()) {
        Some(version) if !version.is_empty() => Ok(version.to_string()),
        _ => Err(format!("desktop package: {label} has no version")),
    }
}

/// Resolve a named release target and reject hosts that cannot execute its packaged runtime.
pub fn resolve_desktop_package_target(
    name: &str,
    host_platform: &str,
    host_arch: &str,
) -> Result<DesktopPackageTarget, String> {
    let Some(target) = target_by_name(name) else {
        return Err(format!(
            "desktop package: unsupported target {}; expected mac-arm64, mac-x64, win-x64",
            dsh_prelude::serde_json::to_string(name).unwrap_or_else(|_| name.to_string())
        ));
    };
    if target.platform == "win32" && (host_platform != "win32" || host_arch != "x64") {
        return Err("desktop package: win-x64 requires a Windows x64 build host".to_string());
    }
    if target.platform == "darwin" && host_platform != "darwin" {
        return Err(format!(
            "desktop package: {name} requires a macOS build host"
        ));
    }
    if name == "mac-arm64" && host_arch != "arm64" {
        return Err("desktop package: mac-arm64 requires an Apple Silicon build host".to_string());
    }
    if name == "mac-x64" && host_arch != "arm64" && host_arch != "x64" {
        return Err(
            "desktop package: mac-x64 requires an Intel Mac or Apple Silicon with Rosetta"
                .to_string(),
        );
    }
    Ok(target)
}

fn host_target_name(platform: &str, arch: &str) -> Result<DesktopPackageTargetName, String> {
    let os = if platform == "darwin" {
        "mac"
    } else if platform == "win32" {
        "win"
    } else {
        platform
    };
    let name = format!("{os}-{arch}");
    target_by_name(&name)
        .map(|target| target.name)
        .ok_or_else(|| format!("desktop package: unsupported build host {platform}-{arch}"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPackageInvocation {
    pub target: DesktopPackageTarget,
    pub directory: bool,
    pub prepare_only: bool,
    pub unsigned: bool,
    pub skip_notarization: bool,
    pub check: bool,
    pub requested_build_version: Option<String>,
}

/// Parse the fixed-target packaging command line.
pub fn parse_desktop_package_invocation(
    argv: &[String],
    host_platform: &str,
    host_arch: &str,
) -> Result<DesktopPackageInvocation, String> {
    let mut directory = false;
    let mut prepare_only = false;
    let mut unsigned = false;
    let mut skip_notarization = false;
    let mut check = false;
    let mut build_version: Option<String> = None;
    let mut build_version_seen = false;
    let mut positionals = Vec::new();
    let filtered: Vec<_> = argv
        .iter()
        .filter(|argument| argument.as_str() != "--")
        .collect();
    let mut index = 0usize;
    while index < filtered.len() {
        let argument = filtered[index].as_str();
        match argument {
            "--dir" => directory = true,
            "--prepare-only" => prepare_only = true,
            "--unsigned" => unsigned = true,
            "--skip-notarization" => skip_notarization = true,
            "--check" => check = true,
            "--build-version" => {
                build_version_seen = true;
                index += 1;
                if index >= filtered.len() {
                    return Err("desktop package: --build-version requires a value".to_string());
                }
                build_version = Some(filtered[index].clone());
            }
            _ if argument.starts_with("--build-version=") => {
                build_version_seen = true;
                build_version = Some(argument.trim_start_matches("--build-version=").to_string());
            }
            _ if argument.starts_with("--") => {
                return Err(format!("desktop package: unknown option {argument}"));
            }
            _ => positionals.push(argument.to_string()),
        }
        index += 1;
    }
    if positionals.len() > 1 {
        return Err("desktop package: expected at most one target".to_string());
    }
    let name = match positionals.first() {
        Some(name) => name.clone(),
        None => host_target_name(host_platform, host_arch)?
            .as_str()
            .to_string(),
    };
    if unsigned && prepare_only {
        return Err("desktop package: --unsigned cannot use --prepare-only".to_string());
    }
    if skip_notarization && (name == "win-x64" || unsigned || prepare_only) {
        return Err("desktop package: --skip-notarization requires a signed macOS build, without --prepare-only".to_string());
    }
    let requested = build_version.map(|value| value.trim().to_string());
    if build_version_seen && requested.as_deref().unwrap_or("").is_empty() {
        return Err("desktop package: --build-version requires a value".to_string());
    }
    Ok(DesktopPackageInvocation {
        target: resolve_desktop_package_target(&name, host_platform, host_arch)?,
        directory,
        prepare_only,
        unsigned,
        skip_notarization,
        check,
        requested_build_version: requested.filter(|_| build_version_seen),
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPrepackagedArtifact {
    pub format: String,
    pub app_path: PathBuf,
    pub output: PathBuf,
}

/// Build the electron-builder command arguments for one validated target.
pub fn desktop_electron_builder_arguments(
    target: DesktopPackageTarget,
    directory: bool,
    artifact: Option<&DesktopPrepackagedArtifact>,
) -> Vec<String> {
    let mut args = vec![
        "exec".to_string(),
        "electron-builder".to_string(),
        "--config".to_string(),
        "electron-builder.config.mjs".to_string(),
        target.builder_platform.to_string(),
    ];
    if let Some(artifact) = artifact {
        args.push(artifact.format.clone());
    }
    args.push(target.builder_arch.to_string());
    args.extend(["--publish".to_string(), "never".to_string()]);
    if directory {
        args.push("--dir".to_string());
    }
    if let Some(artifact) = artifact {
        if target.platform == "darwin" {
            args.push("--config.mac.notarize=false".to_string());
        }
        args.extend([
            "--prepackaged".to_string(),
            artifact.app_path.to_string_lossy().into_owned(),
            "--config.directories.output".to_string(),
            artifact.output.to_string_lossy().into_owned(),
        ]);
    }
    args
}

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
    target: DesktopPackageTargetName,
    environment: &PackageEnvironment,
    app_root: &Path,
) -> Result<DesktopTargetBuildPaths, String> {
    let build_root = app_root.join(".desktop-build");
    let cache_root = environment
        .get("DSH_DESKTOP_PACKAGE_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| build_root.clone());
    if cache_root.as_os_str().is_empty()
        || !cache_root.is_absolute()
        || cache_root.to_string_lossy().contains('\0')
    {
        return Err(
            "desktop package: DSH_DESKTOP_PACKAGE_CACHE_DIR must be a nonempty absolute directory"
                .to_string(),
        );
    }
    let root = build_root.join("targets").join(target.as_str());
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

pub fn desktop_artifact_output(
    paths: &DesktopTargetBuildPaths,
    invocation: &DesktopPackageInvocation,
) -> (PathBuf, &'static str) {
    if invocation.unsigned {
        (paths.unsigned_artifacts.clone(), "-unsigned")
    } else if invocation.skip_notarization {
        (paths.unnotarized_artifacts.clone(), "-unnotarized")
    } else {
        (paths.artifacts.clone(), "")
    }
}

/// Facts needed for the release record whose ownership belongs to update config/commit lanes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopReleaseRecordInput {
    pub build_version: String,
    pub environment: String,
    pub channel: String,
    pub public_url: String,
    pub commit: Option<String>,
    pub dirty: Option<bool>,
}

pub fn desktop_build_record_filename(target: DesktopPackageTargetName) -> String {
    format!("desktop-release-{}.json", target.as_str())
}

/// Write the release record atomically through a same-directory temporary file.
pub fn write_release_record(
    target: DesktopPackageTarget,
    input: &DesktopReleaseRecordInput,
    artifacts_root: impl AsRef<Path>,
) -> Result<PathBuf, String> {
    let record_path = artifacts_root
        .as_ref()
        .join(desktop_build_record_filename(target.name));
    let temporary_path = PathBuf::from(format!("{}.tmp", record_path.display()));
    let mut value = dsh_prelude::serde_json::json!({
        "schemaVersion": 1,
        "target": target.name.as_str(),
        "version": input.build_version,
        "environment": input.environment,
        "channel": input.channel,
        "publicUrl": input.public_url,
    });
    if let (Some(commit), Some(dirty)) = (&input.commit, input.dirty) {
        value["commit"] = dsh_prelude::serde_json::json!(commit);
        value["dirty"] = dsh_prelude::serde_json::json!(dirty);
    }
    let body = format!(
        "{}\n",
        dsh_prelude::serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
    );
    fs::write(&temporary_path, body).map_err(|error| error.to_string())?;
    fs::rename(&temporary_path, &record_path).map_err(|error| error.to_string())?;
    Ok(record_path)
}

/// One subprocess invocation in the packaging orchestration plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackagingSubprocess {
    pub stage: String,
    pub args: Vec<String>,
    pub cwd_role: &'static str,
    pub environment_role: &'static str,
    pub timeout_ms: Option<u64>,
}

/// Ordered packaging plan. `WindowsPackAndRuntime` means the two independent preparation chains
/// must overlap and both settle before any later step, including after one failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PackagingStep {
    Run(PackagingSubprocess),
    WindowsPackAndRuntime {
        pack: Vec<PackagingSubprocess>,
        runtime: PackagingSubprocess,
    },
    RemoveReleaseRecord,
    RemovePackedLandlock,
    CreatePackedLandlock,
    WriteReleaseRecord,
    MacArtifacts,
    MacNotarizeDirectory,
}

fn subprocess(
    stage: impl Into<String>,
    args: &[&str],
    cwd_role: &'static str,
    environment_role: &'static str,
) -> PackagingSubprocess {
    PackagingSubprocess {
        stage: stage.into(),
        args: args.iter().map(|arg| (*arg).to_string()).collect(),
        cwd_role,
        environment_role,
        timeout_ms: None,
    }
}

fn windows_pack_concurrency(environment: &PackageEnvironment) -> u64 {
    environment
        .get("DSH_DESKTOP_WINDOWS_PACK_CONCURRENCY")
        .and_then(|value| value.parse().ok())
        .unwrap_or(4)
}

fn mac_pack_concurrency(environment: &PackageEnvironment) -> u64 {
    environment
        .get("DSH_DESKTOP_MACOS_PACK_CONCURRENCY")
        .and_then(|value| value.parse().ok())
        .unwrap_or(4)
}

/// Construct the exact high-level packaging stage sequence. The executor owns process lifetimes,
/// signing-stage locks, proxy restoration, and notarization facade implementations.
pub fn package_target_plan(
    invocation: &DesktopPackageInvocation,
    environment: &PackageEnvironment,
) -> Vec<PackagingStep> {
    let target = invocation.target;
    let sign_primary =
        target.platform == "win32" && !invocation.unsigned && !invocation.prepare_only;
    let concurrency = if target.platform == "darwin" {
        mac_pack_concurrency(environment)
    } else {
        windows_pack_concurrency(environment)
    };
    let concurrency_value = concurrency.to_string();
    let mut steps = Vec::new();
    if !invocation.prepare_only && !invocation.unsigned && !invocation.skip_notarization {
        steps.push(PackagingStep::RemoveReleaseRecord);
    }
    if sign_primary {
        steps.push(PackagingStep::Run(PackagingSubprocess {
            timeout_ms: Some(60_000),
            ..subprocess(
                "preflight:windows-signing",
                &[
                    "--import",
                    "tsx/esm",
                    "apps/desktop/scripts/windows-signing-preflight.ts",
                ],
                "app",
                "electron-builder",
            )
        }));
    }
    steps.push(PackagingStep::Run(subprocess(
        "run build",
        if invocation.unsigned {
            &["run", "build", "--profile", "local"]
        } else {
            &["run", "build:official"]
        },
        "repository",
        "build",
    )));
    let pack_args = |family: &str| -> Vec<String> {
        let mut args = if invocation.unsigned {
            vec![
                "exec".into(),
                "tsx".into(),
                "apps/desktop/scripts/pack-local-packages.ts".into(),
            ]
        } else {
            vec![
                "run".into(),
                "release:pack".into(),
                "--family".into(),
                family.into(),
            ]
        };
        args.extend([
            "--out".into(),
            "<packed-dsh>".into(),
            "--concurrency".into(),
            concurrency_value.clone(),
        ]);
        args
    };
    let mut pack = vec![
        PackagingSubprocess {
            stage: format!(
                "run release:pack --family dsh --out <packed-dsh> --concurrency {concurrency}"
            ),
            args: pack_args("dsh"),
            cwd_role: "repository",
            environment_role: "build",
            timeout_ms: None,
        },
        subprocess(
            "--dir apps/desktop-host pack --pack-destination <packed-dsh>",
            &[
                "--dir",
                "apps/desktop-host",
                "pack",
                "--pack-destination",
                "<packed-dsh>",
            ],
            "repository",
            "build",
        ),
        PackagingSubprocess {
            stage: format!(
                "run release:pack --family vendor --out <packed-vendor> --concurrency {concurrency}"
            ),
            args: vec![
                "run".into(),
                "release:pack".into(),
                "--family".into(),
                "vendor".into(),
                "--out".into(),
                "<packed-vendor>".into(),
                "--concurrency".into(),
                concurrency_value.clone(),
            ],
            cwd_role: "repository",
            environment_role: "build",
            timeout_ms: None,
        },
    ];
    pack.extend([
        subprocess(
            "--dir native/system run build:ts",
            &["--dir", "native/system", "run", "build:ts"],
            "repository",
            "build",
        ),
        subprocess(
            "--dir native/system/packages/entry pack --pack-destination <packed-landlock>",
            &[
                "--dir",
                "native/system/packages/entry",
                "pack",
                "--pack-destination",
                "<packed-landlock>",
            ],
            "repository",
            "build",
        ),
    ]);
    let runtime_args: Vec<&str> = if sign_primary {
        vec!["run", "prepare:runtime", "--defer-primary-runtime-smoke"]
    } else {
        vec!["run", "prepare:runtime"]
    };
    let runtime = subprocess("run prepare:runtime", &runtime_args, "app", "download");
    if target.platform == "win32" {
        steps.push(PackagingStep::WindowsPackAndRuntime { pack, runtime });
    } else {
        steps.extend(pack.into_iter().map(PackagingStep::Run));
        steps.push(PackagingStep::Run(runtime));
    }
    if sign_primary {
        steps.push(PackagingStep::Run(subprocess(
            "run sign:primary-runtime",
            &["run", "sign:primary-runtime"],
            "app",
            "electron-builder",
        )));
    }
    steps.push(PackagingStep::Run(subprocess(
        "run prepare:packages",
        &["run", "prepare:packages"],
        "app",
        "target",
    )));
    let prepare_dsh: Vec<&str> = if sign_primary {
        vec!["run", "prepare:dsh", "--defer-runtime-smoke"]
    } else {
        vec!["run", "prepare:dsh"]
    };
    steps.push(PackagingStep::Run(subprocess(
        "run prepare:dsh",
        &prepare_dsh,
        "app",
        "download",
    )));
    if sign_primary {
        steps.push(PackagingStep::Run(subprocess(
            "run sign:primary-runtime --dsh",
            &["run", "sign:primary-runtime", "--dsh"],
            "app",
            "electron-builder",
        )));
    }
    if invocation.prepare_only {
        return steps;
    }
    if target.platform == "darwin"
        && !invocation.unsigned
        && !invocation.skip_notarization
        && !invocation.directory
    {
        steps.push(PackagingStep::MacArtifacts);
    } else if target.platform == "darwin" && !invocation.unsigned && !invocation.skip_notarization {
        steps.push(PackagingStep::MacNotarizeDirectory);
    } else {
        steps.push(PackagingStep::Run(subprocess(
            "exec electron-builder",
            &["<electron-builder-arguments>"],
            "app",
            "electron-builder",
        )));
    }
    let mut smoke = vec!["exec", "tsx", "scripts/smoke-packaged-runtime.ts"];
    if invocation.unsigned {
        smoke.push("--unsigned");
    }
    if invocation.skip_notarization {
        smoke.push("--skip-notarization");
    }
    steps.push(PackagingStep::Run(subprocess(
        "exec tsx scripts/smoke-packaged-runtime.ts",
        &smoke,
        "app",
        "target",
    )));
    if !invocation.directory && !invocation.unsigned && !invocation.skip_notarization {
        steps.push(PackagingStep::WriteReleaseRecord);
    }
    steps
}

pub fn windows_signing_environment_names() -> &'static [&'static str] {
    &WINDOWS_SIGNING_ENV_NAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn target_and_host_validation_matches_oracle() {
        assert_eq!(
            resolve_desktop_package_target("mac-arm64", "darwin", "arm64")
                .unwrap()
                .arch,
            "arm64"
        );
        assert_eq!(
            resolve_desktop_package_target("mac-x64", "darwin", "arm64")
                .unwrap()
                .arch,
            "x64"
        );
        assert!(
            resolve_desktop_package_target("win-x64", "darwin", "arm64")
                .unwrap_err()
                .contains("Windows x64")
        );
        assert!(
            resolve_desktop_package_target("mac-arm64", "darwin", "x64")
                .unwrap_err()
                .contains("Apple Silicon")
        );
        assert!(
            resolve_desktop_package_target("mac-x64", "darwin", "ppc64")
                .unwrap_err()
                .contains("Rosetta")
        );
    }

    #[test]
    fn parses_flags_separator_and_version() {
        let invocation = parse_desktop_package_invocation(
            &argv(&["mac-arm64", "--", "--build-version", "auto"]),
            "darwin",
            "arm64",
        )
        .unwrap();
        assert_eq!(invocation.requested_build_version.as_deref(), Some("auto"));
        assert!(
            parse_desktop_package_invocation(
                &argv(&["--unsigned", "--prepare-only"]),
                "win32",
                "x64"
            )
            .is_err()
        );
        assert!(
            parse_desktop_package_invocation(
                &argv(&["win-x64", "--skip-notarization"]),
                "win32",
                "x64"
            )
            .is_err()
        );
        assert!(
            parse_desktop_package_invocation(&argv(&["--", "--check"]), "darwin", "arm64")
                .unwrap()
                .check
        );
    }

    #[test]
    fn unsigned_scrubs_certificate_inputs_exactly() {
        let environment: PackageEnvironment = [
            ("DSH_DESKTOP_APP_ID", "com.example.desktop"),
            ("DSH_DESKTOP_WINDOWS_TOKEN_PIN", "token-secret"),
            ("CSC_LINK", "private.pfx"),
            ("CSC_KEY_PASSWORD", "secret"),
            ("WIN_CSC_LINK", "windows.pfx"),
            ("CSC_IDENTITY_AUTO_DISCOVERY", "true"),
            ("APPLE_API_KEY", "private.p8"),
            ("APPLE_APP_SPECIFIC_PASSWORD", "apple-secret"),
            ("DSH_DESKTOP_MACOS_SIGNING_IDENTITY", "Example Company"),
            ("DSH_DESKTOP_MACOS_TEAM_ID", "TEAMID1234"),
            ("DSH_DESKTOP_MACOS_PACK_CONCURRENCY", "2"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let scrubbed = desktop_electron_builder_environment(&environment, true);
        assert_eq!(scrubbed.len(), 4);
        assert_eq!(
            scrubbed.get("DSH_DESKTOP_APP_ID").unwrap(),
            "com.example.desktop"
        );
        assert_eq!(
            scrubbed.get("CSC_IDENTITY_AUTO_DISCOVERY").unwrap(),
            "false"
        );
        assert_eq!(scrubbed.get("DSH_DESKTOP_UNSIGNED").unwrap(), "1");
    }

    #[test]
    fn builder_arguments_match_oracle_order() {
        let target = resolve_desktop_package_target("mac-arm64", "darwin", "arm64").unwrap();
        assert_eq!(
            desktop_electron_builder_arguments(target, false, None),
            vec![
                "exec",
                "electron-builder",
                "--config",
                "electron-builder.config.mjs",
                "--mac",
                "--arm64",
                "--publish",
                "never"
            ]
        );
        assert!(
            desktop_electron_builder_arguments(target, true, None).contains(&"--dir".to_string())
        );
    }
}
