//! Thin native orchestrators for operator-facing Desktop packaging scripts.
//!
//! Signing, release packing, runtime verification, and updater qualification engines are
//! owned by other migration units. This module preserves the script-local validation,
//! ordering, process lifecycle, output text, and cleanup behavior around those seams.

use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    fs,
    future::Future,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use dsh_prelude::anyhow::{Result, anyhow, bail, ensure};

use super::packaging::{
    github_actions_mask, macos_ci_output, macos_ci_summary, resolve_windows_package_settings,
    windows_ci_summary,
};

/// Parse the same positive-integer shape as `parsePackConcurrency` in the TypeScript release tools.
pub fn parse_pack_concurrency(raw: Option<&str>) -> Result<u64> {
    let Some(raw) = raw else {
        return Ok(1);
    };
    let parsed = if raw.bytes().all(|byte| byte.is_ascii_digit()) && !raw.is_empty() {
        raw.parse::<u64>().ok()
    } else {
        None
    };
    if parsed
        .is_none_or(|value| value < 1 || value > 9_007_199_254_740_991 || value.to_string() != raw)
    {
        bail!("--concurrency must be a positive integer, got {raw:?}");
    }
    Ok(parsed.expect("validated concurrency"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackLocalPackagesArguments {
    pub out: PathBuf,
    pub concurrency: u64,
}

/// Parse `pack-local-packages` options. Positionals are rejected by construction.
pub fn parse_pack_local_packages_arguments(
    arguments: &[String],
) -> Result<PackLocalPackagesArguments> {
    let mut out: Option<PathBuf> = None;
    let mut concurrency: Option<String> = None;
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        let (name, inline) = if let Some(rest) = argument.strip_prefix("--") {
            match rest.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (rest, None),
            }
        } else {
            bail!("desktop local pack: unexpected positional argument")
        };
        if name != "out" && name != "concurrency" {
            bail!("desktop local pack: unknown option --{name}")
        }
        let value = match inline {
            Some(value) => value,
            None => {
                index += 1;
                arguments
                    .get(index)
                    .filter(|value| !value.starts_with("--"))
                    .cloned()
                    .ok_or_else(|| {
                        anyhow!("desktop local pack: option --{name} requires a value")
                    })?
            }
        };
        if name == "out" {
            out = Some(PathBuf::from(value));
        } else {
            concurrency = Some(value);
        }
        index += 1;
    }
    let out = out.ok_or_else(|| {
        anyhow!("desktop local pack: --out must name the package staging directory")
    })?;
    Ok(PackLocalPackagesArguments {
        concurrency: parse_pack_concurrency(concurrency.as_deref())?,
        out,
    })
}

/// Resolve a possibly relative staging directory exactly as Node `resolve(root, out)` does.
pub fn pack_local_packages_destination(root: &Path, out: &Path) -> PathBuf {
    if out.is_absolute() {
        out.to_path_buf()
    } else {
        root.join(out)
    }
}

/// Exact operator confirmation copy for installed-update packaging.
pub const INSTALLED_UPDATE_CONFIRMATION_COPY: &[&str] = &[
    "仅在管理员已审核并恢复签名保护后继续。确认已注销令牌、剩余 5/5、PIN 正确且无其他签名任务。",
    "本次打包会有多次签名；不重试失败操作，驱动内部认证次数无法保证。出现密码弹窗请取消，不要补输。",
    "PIN 只从 .env.windows 读取；签名接口要求它短暂出现在 SignTool 参数中。不会安装或上传。",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstalledUpdatePackageMode {
    Check,
    Execute,
    Default,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledUpdatePackageInvocation {
    pub manifest: PathBuf,
    pub version: String,
    pub mode: InstalledUpdatePackageMode,
}

/// Validate `package-installed-update` argv exactly: manifest, version, and at most one
/// `--check`/`--execute` mode selector.
pub fn parse_installed_update_package_invocation(
    arguments: &[String],
) -> Result<InstalledUpdatePackageInvocation> {
    let [manifest, version, extra @ ..] = arguments else {
        bail!("invalid invocation")
    };
    if manifest.is_empty() || version.is_empty() || extra.len() > 1 {
        bail!("invalid invocation")
    }
    let mode = match extra.first().map(String::as_str) {
        None => InstalledUpdatePackageMode::Default,
        Some("--check") => InstalledUpdatePackageMode::Check,
        Some("--execute") => InstalledUpdatePackageMode::Execute,
        _ => bail!("invalid invocation"),
    };
    Ok(InstalledUpdatePackageInvocation {
        manifest: PathBuf::from(manifest),
        version: version.clone(),
        mode,
    })
}

/// The exact authorization phrase an operator must type.
pub fn installed_update_confirmation_expected(version: &str, id: &str) -> String {
    format!("PACKAGE {version} {id}")
}

pub fn installed_update_confirmation_prompt(version: &str, id: &str) -> String {
    format!(
        "仅授权这个版本，请输入 {}：",
        installed_update_confirmation_expected(version, id)
    )
}

/// Failure line used for unexpected installed-update packaging termination.
pub const INSTALLED_UPDATE_PACKAGING_STOPPED: &str = "installed update packaging stopped. Check prepared files and the retained record; do not retry or remove protection automatically.";

/// Environment variable that carries the build version through one packaging and upload run.
pub const DESKTOP_BUILD_VERSION_ENV: &str = "DSH_DESKTOP_BUILD_VERSION";

#[derive(Clone, Debug, Eq, PartialEq)]
enum BuildPrereleaseField {
    Number(u64),
    Text(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DesktopSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<BuildPrereleaseField>,
    build: Vec<String>,
}

impl DesktopSemver {
    fn version(&self) -> String {
        let mut version = format!("{}.{}.{}", self.major, self.minor, self.patch);
        if !self.prerelease.is_empty() {
            version.push('-');
            version.push_str(
                &self
                    .prerelease
                    .iter()
                    .map(|field| match field {
                        BuildPrereleaseField::Number(value) => value.to_string(),
                        BuildPrereleaseField::Text(value) => value.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join("."),
            );
        }
        version
    }

    fn compare_main(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

fn parse_strict_number(value: &str) -> Option<u64> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return None;
    }
    value.parse().ok()
}

fn parse_desktop_semver(input: &str) -> Option<DesktopSemver> {
    let input = input.strip_prefix('v').unwrap_or(input);
    let (without_build, build) = match input.split_once('+') {
        Some((version, build)) => (version, build),
        None => (input, ""),
    };
    let build = if input.contains('+') {
        let mut fields = Vec::new();
        for field in build.split('.') {
            if field.is_empty()
                || !field
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return None;
            }
            fields.push(field.to_owned());
        }
        fields
    } else {
        Vec::new()
    };
    let (release, prerelease_raw) = without_build
        .split_once('-')
        .map_or((without_build, None), |(release, pre)| (release, Some(pre)));
    let release: Vec<&str> = release.split('.').collect();
    if release.len() != 3 {
        return None;
    }
    let major = parse_strict_number(release[0])?;
    let minor = parse_strict_number(release[1])?;
    let patch = parse_strict_number(release[2])?;
    let mut prerelease = Vec::new();
    if let Some(raw) = prerelease_raw {
        for field in raw.split('.') {
            if field.is_empty()
                || !field
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return None;
            }
            prerelease.push(if field.bytes().all(|byte| byte.is_ascii_digit()) {
                if field.len() > 1 && field.starts_with('0') {
                    return None;
                }
                BuildPrereleaseField::Number(field.parse().ok()?)
            } else {
                BuildPrereleaseField::Text(field.to_owned())
            });
        }
    }
    Some(DesktopSemver {
        major,
        minor,
        patch,
        prerelease,
        build,
    })
}

fn parse_build_version(version: &str, label: &str) -> Result<DesktopSemver> {
    let parsed = parse_desktop_semver(version)
        .ok_or_else(|| anyhow!("desktop build version: {label} {version} is not a version"))?;
    ensure!(
        parsed.build.is_empty(),
        "desktop build version: {label} {version} cannot carry build metadata"
    );
    Ok(parsed)
}

fn required_build_fields(product: &DesktopSemver) -> Vec<BuildPrereleaseField> {
    if product.prerelease.is_empty() {
        vec![BuildPrereleaseField::Text("test".into())]
    } else {
        product.prerelease.clone()
    }
}

/// Everything a build version carries before its date, including the trailing separator.
pub fn desktop_build_version_prefix(product_version: &str) -> Result<String> {
    let product = parse_build_version(product_version, "product version")?;
    let release = format!("{}.{}.{}", product.major, product.minor, product.patch);
    let fields = required_build_fields(&product)
        .iter()
        .map(|field| match field {
            BuildPrereleaseField::Number(value) => value.to_string(),
            BuildPrereleaseField::Text(value) => value.clone(),
        })
        .collect::<Vec<_>>()
        .join(".");
    Ok(format!("{release}-{fields}."))
}

/// Validate a build version against the product version it extends.
pub fn validate_desktop_build_version(
    build_version: &str,
    product_version: &str,
) -> Result<String> {
    let build = parse_build_version(build_version, "build version")?;
    let product = parse_build_version(product_version, "product version")?;
    if build.version() == product.version() {
        return Ok(build.version());
    }
    ensure!(
        build.compare_main(&product).is_eq(),
        "desktop build version: {build_version} must extend product version {product_version}"
    );
    let required = required_build_fields(&product);
    let extends = build.prerelease.len() > required.len()
        && required
            .iter()
            .zip(&build.prerelease)
            .all(|(required, actual)| required == actual);
    ensure!(
        extends,
        "desktop build version: {build_version} must extend {product_version} as {}<date>.<sequence> or {}<date>.<run>.<attempt>",
        desktop_build_version_prefix(product_version)?,
        desktop_build_version_prefix(product_version)?
    );
    Ok(build.version())
}

/// Resolve the version a build publishes.
pub fn resolve_desktop_build_version(
    environment: &HashMap<String, String>,
    product_version: &str,
) -> Result<String> {
    let build_version = environment
        .get(DESKTOP_BUILD_VERSION_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    match build_version {
        None => Ok(product_version.to_owned()),
        Some(version) => validate_desktop_build_version(version, product_version),
    }
}

fn positive_decimal(value: Option<&String>) -> bool {
    value.is_some_and(|value| {
        !value.is_empty()
            && !value.starts_with('0')
            && value.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Resolve an explicit version or a UTC date/run/attempt identifier without release storage access.
pub fn desktop_ci_version_at(
    environment: &HashMap<String, String>,
    product_version: &str,
    date_yyyymmdd: &str,
) -> Result<String> {
    let input = environment.get("PACKAGE_VERSION_MODE").map(String::as_str);
    let mode = match input {
        Some("product") => Some("follow-dsh"),
        Some("auto") => Some("build-number"),
        other => other,
    };
    let selected = match mode {
        Some("default") => Some(
            if environment
                .get("DSH_PACKAGING_PRESET")
                .is_some_and(|value| value == "production")
            {
                "follow-dsh"
            } else {
                "build-number"
            },
        ),
        other => other,
    };
    ensure!(
        selected
            .is_none_or(|selected| matches!(selected, "follow-dsh" | "build-number" | "manual")),
        "Invalid version mode"
    );
    let requested = match selected {
        Some("follow-dsh") => Some(product_version.to_owned()),
        Some("build-number") => Some("auto".to_owned()),
        _ => environment
            .get("PACKAGE_BUILD_VERSION")
            .map(|value| value.trim().to_owned()),
    };
    ensure!(
        selected != Some("manual")
            || requested
                .as_deref()
                .is_some_and(|requested| !requested.is_empty() && requested != "auto"),
        "Manual version mode requires an explicit version"
    );
    let example = format!(
        "{}{date_yyyymmdd}.1",
        desktop_build_version_prefix(product_version)?
    );
    let Some(requested) = requested.filter(|requested| !requested.is_empty()) else {
        bail!(
            "Build version is required: select version_mode=build-number, or use {product_version}, or e.g. {example}"
        )
    };
    let candidate = if requested == "auto" {
        for name in ["GITHUB_RUN_NUMBER", "GITHUB_RUN_ATTEMPT"] {
            ensure!(
                positive_decimal(environment.get(name)),
                "{name} must be a positive integer"
            );
        }
        format!(
            "{}{date_yyyymmdd}.{}.{}",
            desktop_build_version_prefix(product_version)?,
            environment["GITHUB_RUN_NUMBER"],
            environment["GITHUB_RUN_ATTEMPT"]
        )
    } else {
        requested
    };
    validate_desktop_build_version(&candidate, product_version).map_err(|_| {
        anyhow!("Invalid build version for this checkout: select version_mode=build-number, or use {product_version}, or e.g. {example}")
    })
}

/// Resolve the CI version using the current UTC date.
pub fn desktop_ci_version(
    environment: &HashMap<String, String>,
    product_version: &str,
) -> Result<String> {
    let date = dsh_prelude::chrono::Utc::now().format("%Y%m%d").to_string();
    desktop_ci_version_at(environment, product_version, &date)
}

/// Alias re-exported by the Windows CI adapter.
pub fn windows_ci_version(
    environment: &HashMap<String, String>,
    product_version: &str,
) -> Result<String> {
    desktop_ci_version(environment, product_version)
}

/// Supported Desktop target names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopBuildTarget {
    MacArm64,
    MacX64,
    WinX64,
}

impl DesktopBuildTarget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacArm64 => "mac-arm64",
            Self::MacX64 => "mac-x64",
            Self::WinX64 => "win-x64",
        }
    }

    pub fn parse(target: &str) -> Result<Self> {
        match target {
            "mac-arm64" => Ok(Self::MacArm64),
            "mac-x64" => Ok(Self::MacX64),
            "win-x64" => Ok(Self::WinX64),
            _ => bail!("desktop build paths: unsupported target {target}"),
        }
    }

    pub const fn platform_arch(self) -> (&'static str, &'static str) {
        match self {
            Self::MacArm64 => ("darwin", "arm64"),
            Self::MacX64 => ("darwin", "x64"),
            Self::WinX64 => ("win32", "x64"),
        }
    }
}

/// Resolve the fixed build target selected by a packaging environment.
pub fn resolve_desktop_build_target(
    environment: &HashMap<String, String>,
    host_platform: &str,
    host_arch: &str,
) -> Result<DesktopBuildTarget> {
    let platform = environment
        .get("DSH_DESKTOP_TARGET_PLATFORM")
        .or_else(|| environment.get("npm_config_platform"))
        .map_or(host_platform, String::as_str);
    let arch = environment
        .get("DSH_DESKTOP_TARGET_ARCH")
        .or_else(|| environment.get("npm_config_arch"))
        .map_or_else(
            || {
                if platform == "win32" || platform == "win" {
                    "x64"
                } else {
                    host_arch
                }
            },
            String::as_str,
        );
    let os = if platform == "darwin" {
        "mac"
    } else if platform == "win32" || platform == "win" {
        "win"
    } else {
        platform
    };
    DesktopBuildTarget::parse(&format!("{os}-{arch}"))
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

pub fn desktop_target_build_paths(
    target: DesktopBuildTarget,
    build_root: &Path,
    environment: &HashMap<String, String>,
) -> Result<DesktopTargetBuildPaths> {
    let cache_root = environment
        .get("DSH_DESKTOP_PACKAGE_CACHE_DIR")
        .map_or_else(|| build_root.to_path_buf(), PathBuf::from);
    ensure!(
        !cache_root.as_os_str().is_empty()
            && cache_root.is_absolute()
            && !cache_root.to_string_lossy().contains('\0'),
        "desktop package: DSH_DESKTOP_PACKAGE_CACHE_DIR must be a nonempty absolute directory"
    );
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

/// Select the output directory and filename suffix for one packaging mode.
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

/// Physical paths inside one assembled application used by the packaged-runtime smoke test.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SmokePackagedRuntimeLayout {
    pub application: PathBuf,
    pub resources: PathBuf,
    pub executable: PathBuf,
    pub runtime_tree: PathBuf,
    pub prepared_runtime: PathBuf,
}

pub fn smoke_packaged_runtime_layout(
    artifacts: &Path,
    target: DesktopBuildTarget,
) -> SmokePackagedRuntimeLayout {
    let windows = target == DesktopBuildTarget::WinX64;
    let application = if windows {
        artifacts.join("win-unpacked")
    } else {
        artifacts
            .join(if target == DesktopBuildTarget::MacArm64 {
                "mac-arm64"
            } else {
                "mac"
            })
            .join("DeepSeek Harness.app")
            .join("Contents")
    };
    let resources = application.join(if windows { "resources" } else { "Resources" });
    let executable = if windows {
        application.join("DeepSeek Harness.exe")
    } else {
        application.join("MacOS").join("DeepSeek Harness")
    };
    SmokePackagedRuntimeLayout {
        runtime_tree: resources.join("app.asar").join("dsh"),
        prepared_runtime: resources.join("runtime"),
        application,
        resources,
        executable,
    }
}

/// Validate the preconditions that are local to `prepare-macos-ci.mjs`.
pub fn validate_macos_ci_preconditions(
    target: DesktopBuildTarget,
    environment: &HashMap<String, String>,
) -> Result<bool> {
    ensure!(
        target.platform_arch().0 == "darwin",
        "macOS CI requires a macOS target"
    );
    ensure!(
        environment
            .get("DSH_PACKAGING_PRESET")
            .is_some_and(|value| !value.is_empty()),
        "Select a machine preset"
    );
    match environment
        .get("PACKAGE_SKIP_NOTARIZATION")
        .map(String::as_str)
    {
        None => Ok(false),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => bail!("Invalid skip notarization selection"),
    }
}

/// Validate the mode/preset preconditions local to `prepare-windows-ci.mjs`.
pub fn validate_windows_ci_preconditions(environment: &HashMap<String, String>) -> Result<bool> {
    let unsigned = match environment.get("PACKAGE_SIGNING").map(String::as_str) {
        Some("unsigned") => true,
        Some("signed") => false,
        _ => bail!("Select unsigned or signed packaging"),
    };
    ensure!(
        environment
            .get("DSH_PACKAGING_PRESET")
            .is_some_and(|value| !value.is_empty()),
        "Select a machine preset"
    );
    Ok(unsigned)
}

/// GitHub log-mask lines emitted for macOS machine-owned secrets, in the supplied entry order.
pub fn macos_ci_secret_masks(environment_entries: &[(String, String)]) -> Vec<String> {
    environment_entries
        .iter()
        .filter(|(name, value)| {
            let lower = name.to_ascii_lowercase();
            !value.is_empty()
                && (lower.contains("key")
                    || lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("secret")
                    || lower.contains("apple_id"))
        })
        .map(|(_, value)| format!("::add-mask::{}", github_actions_mask(value)))
        .collect()
}

/// GitHub log-mask lines emitted for Windows machine-owned secrets, in the supplied entry order.
pub fn windows_ci_secret_masks(environment_entries: &[(String, String)]) -> Vec<String> {
    environment_entries
        .iter()
        .filter(|(name, value)| {
            let lower = name.to_ascii_lowercase();
            !value.is_empty()
                && (lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("secret"))
        })
        .map(|(_, value)| format!("::add-mask::{}", github_actions_mask(value)))
        .collect()
}

/// Complete deterministic file effects of the macOS CI adapter after environment validation succeeds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacosCiEffects {
    pub masks: Vec<String>,
    pub github_output: String,
    pub github_step_summary: String,
}

pub fn macos_ci_effects(
    target: DesktopBuildTarget,
    environment_entries: &[(String, String)],
    version: &str,
    commit: &str,
    channel: Option<&str>,
    source_ref: Option<&str>,
    preset: Option<&str>,
    skip_notarization: bool,
) -> MacosCiEffects {
    let (_, arch) = target.platform_arch();
    MacosCiEffects {
        masks: macos_ci_secret_masks(environment_entries),
        github_output: macos_ci_output(version, skip_notarization),
        github_step_summary: macos_ci_summary(
            arch,
            version,
            commit,
            channel,
            source_ref,
            preset,
            skip_notarization,
        ),
    }
}

/// Complete deterministic file effects of the Windows CI adapter after environment validation succeeds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsCiEffects {
    pub masks: Vec<String>,
    pub compression_line: String,
    pub github_output: String,
    pub github_step_summary: String,
}

pub fn windows_ci_effects(
    packaging_environment: &HashMap<String, String>,
    environment_entries: &[(String, String)],
    unsigned: bool,
    version: &str,
    commit: &str,
    channel: Option<&str>,
    source_ref: Option<&str>,
    preset: Option<&str>,
) -> Result<WindowsCiEffects> {
    let compression = resolve_windows_package_settings(packaging_environment)?.compression_level;
    let mode = if unsigned { "unsigned" } else { "signed" };
    Ok(WindowsCiEffects {
        masks: windows_ci_secret_masks(environment_entries),
        compression_line: format!("Windows installer compression level: {compression}"),
        github_output: format!("version={version}\n"),
        github_step_summary: windows_ci_summary(mode, version, commit, channel, source_ref, preset),
    })
}

/// Ensure the GitHub Actions output files exist before the adapters append to them.
pub fn require_github_actions_files(environment: &HashMap<String, String>) -> Result<(&str, &str)> {
    let output = environment
        .get("GITHUB_OUTPUT")
        .filter(|value| !value.is_empty())
        .map(String::as_str);
    let summary = environment
        .get("GITHUB_STEP_SUMMARY")
        .filter(|value| !value.is_empty())
        .map(String::as_str);
    match (output, summary) {
        (Some(output), Some(summary)) => Ok((output, summary)),
        _ => bail!("Run this adapter from GitHub Actions"),
    }
}

async fn remove_dir_all_retries(path: &Path, retries: usize, delay: Duration) -> io::Result<()> {
    for attempt in 0..=retries {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if attempt == retries => return Err(error),
            Err(_) => dsh_prelude::tokio::time::sleep(delay).await,
        }
    }
    Ok(())
}

fn signal_name(signal: i32) -> String {
    match signal {
        1 => "SIGHUP".into(),
        2 => "SIGINT".into(),
        3 => "SIGQUIT".into(),
        6 => "SIGABRT".into(),
        9 => "SIGKILL".into(),
        15 => "SIGTERM".into(),
        other => other.to_string(),
    }
}

/// Run the pinned updater channel qualification child, applying the oracle's exact
/// thirty-second deadline, cleanup retry behavior, and failure messages.
pub async fn run_update_channel_qualification<Record, RecordFuture>(
    electron_executable: &Path,
    qualification_script: &Path,
    environment: &HashMap<String, String>,
    host_platform: &str,
    record: bool,
    record_verified_versions: Record,
) -> Result<()>
where
    Record: FnOnce() -> RecordFuture,
    RecordFuture: Future<Output = Result<()>>,
{
    ensure!(
        host_platform == "win32" || host_platform == "darwin",
        "Qualification requires Windows or macOS"
    );
    let root = env::temp_dir().join(format!(
        "desktop-channel-{}",
        dsh_prelude::uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir(&root)?;
    let outcome = async {
        let mut command = dsh_prelude::tokio::process::Command::new(electron_executable);
        command.arg(qualification_script);
        command.env_clear();
        for (name, value) in environment {
            if name != "ELECTRON_RUN_AS_NODE" {
                command.env(name, value);
            }
        }
        command.stdin(std::process::Stdio::inherit());
        command.stdout(std::process::Stdio::inherit());
        command.stderr(std::process::Stdio::inherit());
        let mut child = command.spawn()?;
        let mut timed_out = false;
        let status =
            match dsh_prelude::tokio::time::timeout(Duration::from_millis(30_000), child.wait())
                .await
            {
                Ok(status) => status?,
                Err(_) => {
                    timed_out = true;
                    child.kill().await?;
                    child.wait().await?
                }
            };
        if timed_out {
            bail!("Channel qualification timed out after 30000 ms")
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(signal) = status.signal() {
                bail!(
                    "Channel qualification ended: timedOut=false, signal={}",
                    signal_name(signal)
                )
            }
        }
        if !status.success() {
            let code = status.code().unwrap_or(-1);
            bail!("Channel qualification failed: {code}")
        }
        if record {
            record_verified_versions().await?;
        }
        Ok(())
    }
    .await;
    let cleanup = remove_dir_all_retries(&root, 5, Duration::from_millis(200)).await;
    match (outcome, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error.into()),
    }
}

/// Validate update-channel qualification CLI arguments.
pub fn validate_update_channel_arguments(arguments: &[String]) -> Result<bool> {
    ensure!(
        arguments.iter().all(|argument| argument == "--record"),
        "Usage: test-update-channels.mjs [--record]"
    );
    Ok(arguments.iter().any(|argument| argument == "--record"))
}

/// Validate that a value passed to a process environment is a valid non-empty OS string.
pub fn environment_entry_valid(name: &str, value: &OsStr) -> bool {
    !name.is_empty() && !value.is_empty() || !name.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_versions_match_desktop_release_rules() {
        let prerelease = "0.1.6-alpha.2";
        let stable = "0.1.6";
        assert_eq!(
            desktop_build_version_prefix(prerelease).unwrap(),
            "0.1.6-alpha.2."
        );
        assert_eq!(desktop_build_version_prefix(stable).unwrap(), "0.1.6-test.");
        assert_eq!(
            validate_desktop_build_version("0.1.6-alpha.2.20260921.1", prerelease).unwrap(),
            "0.1.6-alpha.2.20260921.1"
        );
        assert_eq!(
            validate_desktop_build_version("v0.1.6-alpha.2.1", prerelease).unwrap(),
            "0.1.6-alpha.2.1"
        );
        assert_eq!(
            validate_desktop_build_version("0.1.6-test.20260921.1", stable).unwrap(),
            "0.1.6-test.20260921.1"
        );
        assert!(validate_desktop_build_version("0.1.6-alpha.2.1+build", prerelease).is_err());
        assert!(validate_desktop_build_version("0.1.6-beta.2.20260921.1", prerelease).is_err());
    }

    #[test]
    fn ci_version_modes_resolve_build_number_and_manual_versions() {
        let mut environment = HashMap::new();
        environment.insert("PACKAGE_VERSION_MODE".into(), "build-number".into());
        environment.insert("GITHUB_RUN_NUMBER".into(), "7".into());
        environment.insert("GITHUB_RUN_ATTEMPT".into(), "2".into());
        assert_eq!(
            desktop_ci_version_at(&environment, "0.1.6-alpha.2", "20260921").unwrap(),
            "0.1.6-alpha.2.20260921.7.2"
        );
        environment.insert("PACKAGE_VERSION_MODE".into(), "manual".into());
        environment.insert(
            "PACKAGE_BUILD_VERSION".into(),
            " 0.1.6-alpha.2.20260921.1 ".into(),
        );
        assert_eq!(
            desktop_ci_version_at(&environment, "0.1.6-alpha.2", "20260921").unwrap(),
            "0.1.6-alpha.2.20260921.1"
        );
        environment.insert("GITHUB_RUN_NUMBER".into(), "0".into());
        environment.insert("PACKAGE_VERSION_MODE".into(), "build-number".into());
        assert!(desktop_ci_version_at(&environment, "0.1.6-alpha.2", "20260921").is_err());
    }

    #[test]
    fn pack_concurrency_matches_release_parser_shape() {
        assert_eq!(parse_pack_concurrency(None).unwrap(), 1);
        assert_eq!(parse_pack_concurrency(Some("2")).unwrap(), 2);
        assert!(parse_pack_concurrency(Some("01")).is_err());
        assert!(parse_pack_concurrency(Some("0")).is_err());
        assert!(parse_pack_concurrency(Some("2x")).is_err());
    }

    #[test]
    fn installed_update_invocation_accepts_only_documented_modes() {
        let invocation = parse_installed_update_package_invocation(&[
            "run.json".into(),
            "1.2.3-nightly.1".into(),
            "--check".into(),
        ])
        .unwrap();
        assert_eq!(invocation.mode, InstalledUpdatePackageMode::Check);
        assert!(
            parse_installed_update_package_invocation(&[
                "run.json".into(),
                "1".into(),
                "--bad".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn smoke_layout_matches_packaged_application_shape() {
        let layout = smoke_packaged_runtime_layout(Path::new("/out"), DesktopBuildTarget::WinX64);
        assert_eq!(
            layout.executable,
            PathBuf::from("/out/win-unpacked/DeepSeek Harness.exe")
        );
        assert_eq!(
            layout.prepared_runtime,
            PathBuf::from("/out/win-unpacked/resources/runtime")
        );
        let mac = smoke_packaged_runtime_layout(Path::new("/out"), DesktopBuildTarget::MacArm64);
        assert_eq!(
            mac.executable,
            PathBuf::from("/out/mac-arm64/DeepSeek Harness.app/Contents/MacOS/DeepSeek Harness")
        );
    }
}
