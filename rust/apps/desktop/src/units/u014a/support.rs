//! Shared packaging environment, target, version, and path logic ported from
//! the desktop packaging scripts.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use regex::Regex;
use semver::Version;
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
};
use url::Url;

pub type Environment = HashMap<String, String>;
pub type Result<T> = std::result::Result<T, String>;

pub const DESKTOP_AUTO_UPDATE_ENV: &str = "DSH_DESKTOP_AUTO_UPDATE_ENV";
pub const DESKTOP_BUILD_VERSION_ENV: &str = "DSH_DESKTOP_BUILD_VERSION";
pub const DESKTOP_BUILD_COMMIT_ENV: &str = "DSH_DESKTOP_BUILD_COMMIT";
pub const DESKTOP_BUILD_DIRTY_ENV: &str = "DSH_DESKTOP_BUILD_DIRTY";
pub const DESKTOP_APP_ID_ENV: &str = "DSH_DESKTOP_APP_ID";
pub const MACOS_SIGNING_IDENTITY_ENV: &str = "DSH_DESKTOP_MACOS_SIGNING_IDENTITY";
pub const MACOS_TEAM_ID_ENV: &str = "DSH_DESKTOP_MACOS_TEAM_ID";
pub const NPM_REGISTRY_ENV: &str = "DSH_DESKTOP_NPM_REGISTRY";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum DesktopPackageTargetName {
    #[serde(rename = "mac-arm64")]
    MacArm64,
    #[serde(rename = "mac-x64")]
    MacX64,
    #[serde(rename = "win-x64")]
    WinX64,
}

impl DesktopPackageTargetName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MacArm64 => "mac-arm64",
            Self::MacX64 => "mac-x64",
            Self::WinX64 => "win-x64",
        }
    }

    pub fn platform(self) -> &'static str {
        match self {
            Self::MacArm64 | Self::MacX64 => "darwin",
            Self::WinX64 => "win32",
        }
    }

    pub fn arch(self) -> &'static str {
        match self {
            Self::MacArm64 => "arm64",
            Self::MacX64 | Self::WinX64 => "x64",
        }
    }

    pub fn os(self) -> &'static str {
        match self {
            Self::MacArm64 | Self::MacX64 => "mac",
            Self::WinX64 => "win",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "mac-arm64" => Some(Self::MacArm64),
            "mac-x64" => Some(Self::MacX64),
            "win-x64" => Some(Self::WinX64),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

impl DesktopUpdateChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopUpdateEnvironment {
    Test,
    Production,
}

impl DesktopUpdateEnvironment {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Production => "production",
        }
    }
}

pub fn resolve_desktop_update_channel(env: &Environment) -> Result<DesktopUpdateChannel> {
    match env
        .get("DSH_DESKTOP_UPDATE_CHANNEL")
        .map_or("nightly", String::as_str)
    {
        "nightly" => Ok(DesktopUpdateChannel::Nightly),
        "stable" => Ok(DesktopUpdateChannel::Stable),
        _ => Err("desktop auto-update: invalid update channel".to_string()),
    }
}

pub fn desktop_latest_installer_filename(target: DesktopPackageTargetName) -> String {
    match target {
        DesktopPackageTargetName::MacArm64 => "dsh-latest-macos-arm64.dmg".to_string(),
        DesktopPackageTargetName::MacX64 => "dsh-latest-macos-x64.dmg".to_string(),
        DesktopPackageTargetName::WinX64 => "dsh-latest-windows-x64.exe".to_string(),
    }
}

pub fn desktop_website_installer_url(target: DesktopPackageTargetName) -> String {
    format!(
        "https://download.deepseek.com/desktop/{}",
        desktop_latest_installer_filename(target)
    )
}

pub fn resolve_desktop_auto_update_environment(
    env: &Environment,
) -> Result<DesktopUpdateEnvironment> {
    let value = env
        .get(DESKTOP_AUTO_UPDATE_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .unwrap_or("test");
    match value {
        "test" => Ok(DesktopUpdateEnvironment::Test),
        "production" => Ok(DesktopUpdateEnvironment::Production),
        _ => Err(format!(
            "desktop auto-update: {DESKTOP_AUTO_UPDATE_ENV} must be \"test\" or \"production\""
        )),
    }
}

pub fn resolve_desktop_auto_update_target(
    platform: &str,
    arch: &str,
) -> Result<DesktopPackageTargetName> {
    let os = match platform {
        "darwin" => "mac",
        "win32" => "win",
        other => other,
    };
    DesktopPackageTargetName::parse(&format!("{os}-{arch}"))
        .ok_or_else(|| format!("desktop auto-update: unsupported target {os}-{arch}"))
}

pub fn desktop_build_record_filename(target: DesktopPackageTargetName) -> String {
    format!("{}-release.json", target.as_str())
}

/// Node semver accepts one leading `v`; the Rust semver crate does not.
pub fn valid_semver(version: &str) -> Option<String> {
    let candidate = version.strip_prefix('v').unwrap_or(version);
    Version::parse(candidate)
        .ok()
        .map(|parsed| parsed.to_string())
}

pub fn desktop_update_metadata_filename(
    version: &str,
    platform: &str,
    channel: &DesktopUpdateChannel,
) -> Result<String> {
    if valid_semver(version).is_none() {
        return Err(format!(
            "desktop auto-update: invalid Desktop version {}",
            dsh_prelude::serde_json::to_string(version).unwrap_or_else(|_| version.to_string())
        ));
    }
    if platform != "darwin" && platform != "win32" {
        return Err(format!(
            "desktop auto-update: unsupported metadata platform {platform}"
        ));
    }
    Ok(format!(
        "{}{}.yml",
        channel.as_str(),
        if platform == "darwin" { "-mac" } else { "" }
    ))
}

pub fn required_environment_value(env: &Environment, name: &str) -> Result<String> {
    let value = env.get(name).map(|value| value.trim()).unwrap_or("");
    if value.is_empty() {
        Err(format!(
            "desktop auto-update: {name} must be set to a non-empty value"
        ))
    } else {
        Ok(value.to_string())
    }
}

pub fn https_origin(value: &str, name: &str) -> Result<String> {
    let parsed = Url::parse(value)
        .map_err(|_| format!("desktop auto-update: {name} must be an absolute HTTPS origin"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!(
            "desktop auto-update: {name} must be an absolute HTTPS origin without a path, credentials, query, or fragment"
        ));
    }
    Ok(parsed.origin().ascii_serialization())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DesktopAutoUpdateConfig {
    pub environment: DesktopUpdateEnvironment,
    pub channel: DesktopUpdateChannel,
    pub target: DesktopPackageTargetName,
    pub origin: String,
    #[serde(rename = "keyPrefix")]
    pub key_prefix: String,
    #[serde(rename = "binaryKeyPrefix")]
    pub binary_key_prefix: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
}

pub fn resolve_desktop_auto_update_config(
    env: &Environment,
    platform: &str,
    arch: &str,
) -> Result<DesktopAutoUpdateConfig> {
    let channel = resolve_desktop_update_channel(env)?;
    let environment = resolve_desktop_auto_update_environment(env)?;
    let target = resolve_desktop_auto_update_target(platform, arch)?;
    let origin = match environment {
        DesktopUpdateEnvironment::Production => "https://download.deepseek.com".to_string(),
        DesktopUpdateEnvironment::Test => https_origin(
            &required_environment_value(env, "DOWNLOAD_TEST_ORIGIN")?,
            "DOWNLOAD_TEST_ORIGIN",
        )?,
    };
    let mut release_prefix = "dsh-desk".to_string();
    if environment == DesktopUpdateEnvironment::Test {
        let release_id = required_environment_value(env, "DOWNLOAD_TEST_RELEASE_ID")?;
        if !Regex::new(r"^[a-f0-9]{32}$").unwrap().is_match(&release_id) {
            return Err(
                "desktop auto-update: DOWNLOAD_TEST_RELEASE_ID must contain 32 lowercase hexadecimal characters"
                    .to_string(),
            );
        }
        release_prefix.push('/');
        release_prefix.push_str(&release_id);
    }
    let key_prefix = format!("{release_prefix}/feeds/{}", target.as_str());
    let binary_key_prefix = format!(
        "{release_prefix}/bin/{}{}",
        target.as_str(),
        if channel == DesktopUpdateChannel::Stable {
            "/stable"
        } else {
            ""
        }
    );
    Ok(DesktopAutoUpdateConfig {
        environment,
        channel,
        target,
        public_url: format!("{origin}/{key_prefix}/"),
        origin,
        key_prefix,
        binary_key_prefix,
    })
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DesktopUploadConfig {
    #[serde(flatten)]
    pub update: DesktopAutoUpdateConfig,
    pub bucket: String,
    #[serde(rename = "secretIdEnvName")]
    pub secret_id_env_name: String,
    #[serde(rename = "secretKeyEnvName")]
    pub secret_key_env_name: String,
}

pub fn resolve_desktop_upload_config(
    env: &Environment,
    platform: &str,
    arch: &str,
) -> Result<DesktopUploadConfig> {
    let update = resolve_desktop_auto_update_config(env, platform, arch)?;
    let (bucket_env, id_env, key_env) = match update.environment {
        DesktopUpdateEnvironment::Test => (
            "DOWNLOAD_TEST_COS_BUCKET",
            "DOWNLOAD_TEST_COS_SECRET_ID",
            "DOWNLOAD_TEST_COS_SECRET_KEY",
        ),
        DesktopUpdateEnvironment::Production => (
            "DOWNLOAD_PROD_COS_BUCKET",
            "DOWNLOAD_PROD_COS_SECRET_ID",
            "DOWNLOAD_PROD_COS_SECRET_KEY",
        ),
    };
    Ok(DesktopUploadConfig {
        bucket: required_environment_value(env, bucket_env)?,
        secret_id_env_name: id_env.to_string(),
        secret_key_env_name: key_env.to_string(),
        update,
    })
}

fn parse_version(version: &str, label: &str) -> Result<Version> {
    let normalized = valid_semver(version)
        .ok_or_else(|| format!("desktop build version: {label} {version} is not a version"))?;
    let parsed = Version::parse(&normalized)
        .map_err(|_| format!("desktop build version: {label} {version} is not a version"))?;
    if !parsed.build.is_empty() {
        return Err(format!(
            "desktop build version: {label} {version} cannot carry build metadata"
        ));
    }
    Ok(parsed)
}

fn prerelease_fields(version: &Version) -> Vec<String> {
    if version.pre.is_empty() {
        vec!["test".to_string()]
    } else {
        version.pre.split('.').map(str::to_string).collect()
    }
}

fn same_main(left: &Version, right: &Version) -> bool {
    left.major == right.major && left.minor == right.minor && left.patch == right.patch
}

pub fn desktop_build_version_prefix(product_version: &str) -> Result<String> {
    let product = parse_version(product_version, "product version")?;
    let release = format!("{}.{}.{}", product.major, product.minor, product.patch);
    Ok(format!(
        "{release}-{}.",
        prerelease_fields(&product).join(".")
    ))
}

pub fn validate_desktop_build_version(
    build_version: &str,
    product_version: &str,
) -> Result<String> {
    let build = parse_version(build_version, "build version")?;
    let product = parse_version(product_version, "product version")?;
    if build == product {
        return Ok(build.to_string());
    }
    if !same_main(&build, &product) {
        return Err(format!(
            "desktop build version: {build_version} must extend product version {product_version}"
        ));
    }
    let required = prerelease_fields(&product);
    let actual: Vec<String> = if build.pre.is_empty() {
        Vec::new()
    } else {
        build.pre.split('.').map(str::to_string).collect()
    };
    let extends = actual.len() > required.len()
        && required
            .iter()
            .enumerate()
            .all(|(index, field)| actual.get(index) == Some(field));
    if !extends {
        return Err(format!(
            "desktop build version: {build_version} must extend {product_version} as {}<date>.<sequence> or {}<date>.<run>.<attempt>",
            desktop_build_version_prefix(product_version)?,
            desktop_build_version_prefix(product_version)?,
        ));
    }
    Ok(build.to_string())
}

pub fn resolve_desktop_build_version(env: &Environment, product_version: &str) -> Result<String> {
    let build_version = env
        .get(DESKTOP_BUILD_VERSION_ENV)
        .map(|value| value.trim())
        .unwrap_or("");
    if build_version.is_empty() {
        Ok(product_version.to_string())
    } else {
        validate_desktop_build_version(build_version, product_version)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DesktopBuildCommit {
    pub commit: String,
    pub dirty: bool,
}

pub fn resolve_desktop_build_commit(env: &Environment) -> Result<Option<DesktopBuildCommit>> {
    let commit = env
        .get(DESKTOP_BUILD_COMMIT_ENV)
        .map(|value| value.trim())
        .unwrap_or("");
    if commit.is_empty() {
        return Ok(None);
    }
    if !Regex::new(r"^[0-9a-f]{40}$").unwrap().is_match(commit) {
        return Err(format!(
            "desktop build commit: {DESKTOP_BUILD_COMMIT_ENV} must be a commit hash"
        ));
    }
    let dirty = env
        .get(DESKTOP_BUILD_DIRTY_ENV)
        .map(|value| value.trim())
        .unwrap_or("");
    if !dirty.is_empty() && dirty != "0" && dirty != "1" {
        return Err(format!(
            "desktop build commit: {DESKTOP_BUILD_DIRTY_ENV} must be 0 or 1"
        ));
    }
    Ok(Some(DesktopBuildCommit {
        commit: commit.to_string(),
        dirty: dirty == "1",
    }))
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

pub fn desktop_target_build_paths_in(
    target: DesktopPackageTargetName,
    environment: &Environment,
    build_root: &Path,
) -> Result<DesktopTargetBuildPaths> {
    let cache_root = environment
        .get("DSH_DESKTOP_PACKAGE_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| build_root.to_path_buf());
    if cache_root.as_os_str().is_empty()
        || !cache_root.is_absolute()
        || cache_root.as_os_str().to_string_lossy().contains('\0')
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

pub fn desktop_target_build_paths(
    target: DesktopPackageTargetName,
    environment: &Environment,
) -> Result<DesktopTargetBuildPaths> {
    desktop_target_build_paths_in(
        target,
        environment,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(".desktop-build"),
    )
}

pub fn resolve_desktop_build_target(
    env: &Environment,
    host_platform: &str,
    host_arch: &str,
) -> Result<DesktopPackageTargetName> {
    let platform = env
        .get("DSH_DESKTOP_TARGET_PLATFORM")
        .or_else(|| env.get("npm_config_platform"))
        .map_or(host_platform, String::as_str);
    let default_arch = if platform == "win32" || platform == "win" {
        "x64"
    } else {
        host_arch
    };
    let arch = env
        .get("DSH_DESKTOP_TARGET_ARCH")
        .or_else(|| env.get("npm_config_arch"))
        .map_or(default_arch, String::as_str);
    let os = match platform {
        "darwin" => "mac",
        "win32" | "win" => "win",
        other => other,
    };
    DesktopPackageTargetName::parse(&format!("{os}-{arch}"))
        .ok_or_else(|| format!("desktop build paths: unsupported target {os}-{arch}"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopArtifactOutput {
    pub directory: PathBuf,
    pub suffix: &'static str,
}

pub fn desktop_artifact_output(
    paths: &DesktopTargetBuildPaths,
    unsigned: bool,
    skip_notarization: bool,
) -> DesktopArtifactOutput {
    if unsigned {
        DesktopArtifactOutput {
            directory: paths.unsigned_artifacts.clone(),
            suffix: "-unsigned",
        }
    } else if skip_notarization {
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

fn required_release_environment_value(env: &Environment, name: &str) -> Result<String> {
    let value = env.get(name).map(|value| value.trim()).unwrap_or("");
    if value.is_empty() {
        Err(format!(
            "desktop release environment: {name} must be set to a non-empty value"
        ))
    } else {
        Ok(value.to_string())
    }
}

pub fn resolve_npm_registry(env: &Environment) -> Result<String> {
    let configured = env
        .get(NPM_REGISTRY_ENV)
        .map(|value| value.trim())
        .unwrap_or("");
    if configured.is_empty() {
        return Ok("https://registry.npmjs.org/".to_string());
    }
    let parsed = Url::parse(configured).map_err(|_| {
        format!("desktop release environment: {NPM_REGISTRY_ENV} must be an HTTPS origin")
    })?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !(parsed.path() == "/" || parsed.path().is_empty())
    {
        return Err(format!(
            "desktop release environment: {NPM_REGISTRY_ENV} must be an HTTPS origin without credentials, path, query, or fragment"
        ));
    }
    Ok(parsed.origin().ascii_serialization())
}

pub fn resolve_desktop_app_id(env: &Environment) -> Result<String> {
    let app_id = required_release_environment_value(env, DESKTOP_APP_ID_ENV)?;
    if !Regex::new(r"^[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+$")
        .unwrap()
        .is_match(&app_id)
    {
        return Err(format!(
            "desktop release environment: {DESKTOP_APP_ID_ENV} must be a reverse-DNS identifier"
        ));
    }
    Ok(app_id)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacOSSigningEnvironment {
    pub signing_identity: String,
    pub team_id: String,
}

pub fn resolve_macos_signing_environment(env: &Environment) -> Result<MacOSSigningEnvironment> {
    let signing_identity = required_release_environment_value(env, MACOS_SIGNING_IDENTITY_ENV)?;
    if signing_identity.starts_with("Developer ID Application:") {
        return Err(format!(
            "desktop release environment: {MACOS_SIGNING_IDENTITY_ENV} must omit the \"Developer ID Application:\" prefix"
        ));
    }
    let team_id = required_release_environment_value(env, MACOS_TEAM_ID_ENV)?;
    if !Regex::new(r"^[A-Z0-9]{10}$").unwrap().is_match(&team_id) {
        return Err(format!(
            "desktop release environment: {MACOS_TEAM_ID_ENV} must contain 10 uppercase letters or digits"
        ));
    }
    Ok(MacOSSigningEnvironment {
        signing_identity,
        team_id,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MacOSNotarizationEnvironment {
    AppleId {
        apple_id: String,
        apple_id_password: String,
        team_id: String,
    },
    ApiKey {
        apple_api_key: String,
        apple_api_key_id: String,
        apple_api_issuer: String,
    },
    KeychainProfile {
        keychain_profile: String,
        keychain: Option<String>,
    },
}

pub fn resolve_macos_notarization_environment(
    env: &Environment,
) -> Result<MacOSNotarizationEnvironment> {
    if env.contains_key("APPLE_ID")
        || env.contains_key("APPLE_APP_SPECIFIC_PASSWORD")
        || env.contains_key("APPLE_TEAM_ID")
    {
        return Ok(MacOSNotarizationEnvironment::AppleId {
            apple_id: required_release_environment_value(env, "APPLE_ID")?,
            apple_id_password: required_release_environment_value(
                env,
                "APPLE_APP_SPECIFIC_PASSWORD",
            )?,
            team_id: required_release_environment_value(env, "APPLE_TEAM_ID")?,
        });
    }
    if env.contains_key("APPLE_API_KEY")
        || env.contains_key("APPLE_API_KEY_ID")
        || env.contains_key("APPLE_API_ISSUER")
    {
        return Ok(MacOSNotarizationEnvironment::ApiKey {
            apple_api_key: required_release_environment_value(env, "APPLE_API_KEY")?,
            apple_api_key_id: required_release_environment_value(env, "APPLE_API_KEY_ID")?,
            apple_api_issuer: required_release_environment_value(env, "APPLE_API_ISSUER")?,
        });
    }
    let profile = env
        .get("APPLE_KEYCHAIN_PROFILE")
        .map(|value| value.trim())
        .unwrap_or("");
    if !profile.is_empty() {
        let keychain = env
            .get("APPLE_KEYCHAIN")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty());
        return Ok(MacOSNotarizationEnvironment::KeychainProfile {
            keychain_profile: profile.to_string(),
            keychain: keychain.map(str::to_string),
        });
    }
    Err("desktop release environment: macOS packaging requires APPLE_API_KEY, APPLE_API_KEY_ID, and APPLE_API_ISSUER; APPLE_ID, APPLE_APP_SPECIFIC_PASSWORD, and APPLE_TEAM_ID; or APPLE_KEYCHAIN_PROFILE".to_string())
}

fn policy_origin(value: &str, name: &str) -> Result<String> {
    let parsed = Url::parse(value)
        .map_err(|_| format!("desktop package: {name} requires an HTTPS origin"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!(
            "desktop package: {name} requires an HTTPS origin without credentials, path, query, or fragment"
        ));
    }
    Ok(parsed.origin().ascii_serialization())
}

pub fn resolve_desktop_policy_environment(environment: &Environment) -> Result<Value> {
    let deployment = resolve_desktop_auto_update_environment(environment)?;
    let name = if deployment == DesktopUpdateEnvironment::Test {
        "DSH_DESKTOP_MANDATORY_UPDATE_TEST_ORIGIN"
    } else {
        "DSH_DESKTOP_MANDATORY_UPDATE_PROD_ORIGIN"
    };
    let selected = policy_origin(environment.get(name).map_or("", String::as_str), name)?;
    let mut settings = match environment.get("DSH_DESKTOP_MANDATORY_UPDATE_CONFIG") {
        None => Map::new(),
        Some(text) => match dsh_prelude::serde_json::from_str::<Value>(text) {
            Ok(Value::Object(object)) => object,
            Ok(_) => {
                return Err("desktop package: policy options must be an object without origin or authentication; use the deployment origin settings".to_string());
            }
            Err(_) => {
                return Err(
                    "desktop package: DSH_DESKTOP_MANDATORY_UPDATE_CONFIG must be valid JSON"
                        .to_string(),
                );
            }
        },
    };
    if settings.contains_key("origin") || settings.contains_key("authentication") {
        return Err("desktop package: policy options must be an object without origin or authentication; use the deployment origin settings".to_string());
    }
    let pages_value = settings
        .remove("allowedPageOrigins")
        .unwrap_or_else(|| json!([selected.clone()]));
    let pages = pages_value.as_array().cloned().unwrap_or_default();
    if pages.is_empty() {
        return Err("desktop package: allowedPageOrigins must be a nonempty array".to_string());
    }
    let mut normalized_pages = Vec::new();
    for value in pages {
        let Some(text) = value.as_str() else {
            return Err("desktop package: allowedPageOrigins requires an HTTPS origin".to_string());
        };
        normalized_pages.push(json!(policy_origin(text, "allowedPageOrigins")?));
    }
    let auth_origins = settings.remove("allowedAuthOrigins");
    if deployment == DesktopUpdateEnvironment::Test
        && auth_origins
            .as_ref()
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    {
        return Err(
            "desktop package: test policy requires nonempty allowedAuthOrigins".to_string(),
        );
    }
    if deployment == DesktopUpdateEnvironment::Production && auth_origins.is_some() {
        return Err(
            "desktop package: production policy must not configure allowedAuthOrigins".to_string(),
        );
    }
    settings.insert("origin".to_string(), json!(selected));
    settings.insert(
        "allowedPageOrigins".to_string(),
        Value::Array(normalized_pages),
    );
    if deployment == DesktopUpdateEnvironment::Test {
        let mut normalized = Vec::new();
        for value in auth_origins
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
        {
            let Some(text) = value.as_str() else {
                return Err(
                    "desktop package: allowedAuthOrigins requires an HTTPS origin".to_string(),
                );
            };
            normalized.push(json!(policy_origin(text, "allowedAuthOrigins")?));
        }
        settings.insert("allowedAuthOrigins".to_string(), Value::Array(normalized));
    }
    settings.insert(
        "authentication".to_string(),
        json!(if deployment == DesktopUpdateEnvironment::Test {
            "feishu-test"
        } else {
            "anonymous"
        }),
    );
    Ok(Value::Object(settings))
}

pub fn process_environment() -> Environment {
    env::vars().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_version_rules_match_packaging_contract() {
        assert_eq!(
            validate_desktop_build_version("0.1.6-alpha.2.20260921.1", "0.1.6-alpha.2").unwrap(),
            "0.1.6-alpha.2.20260921.1"
        );
        assert_eq!(
            validate_desktop_build_version("0.1.6-test.20260921.1", "0.1.6").unwrap(),
            "0.1.6-test.20260921.1"
        );
        assert!(validate_desktop_build_version("0.1.6-test.20260921.1", "0.1.6-alpha.2").is_err());
        assert!(validate_desktop_build_version("0.1.6-alpha.2.1+build", "0.1.6-alpha.2").is_err());
    }

    #[test]
    fn update_config_scopes_test_release_objects() {
        let env = Environment::from([
            (
                "DOWNLOAD_TEST_ORIGIN".to_string(),
                "https://updates.example.com".to_string(),
            ),
            (
                "DOWNLOAD_TEST_RELEASE_ID".to_string(),
                "0123456789abcdef0123456789abcdef".to_string(),
            ),
            ("DOWNLOAD_TEST_COS_BUCKET".to_string(), "bucket".to_string()),
        ]);
        let update = resolve_desktop_upload_config(&env, "darwin", "arm64").unwrap();
        assert_eq!(
            update.update.key_prefix,
            "dsh-desk/0123456789abcdef0123456789abcdef/feeds/mac-arm64"
        );
        assert_eq!(
            update.update.binary_key_prefix,
            "dsh-desk/0123456789abcdef0123456789abcdef/bin/mac-arm64"
        );
    }
}
