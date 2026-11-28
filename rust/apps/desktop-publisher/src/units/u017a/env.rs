use std::collections::HashMap;

use dsh_prelude::anyhow::{Result, anyhow};

use crate::units::u017a::types::{
    DesktopAutoUpdateTarget, DesktopPublishPreset, DesktopUpdateChannel, Environment,
};

pub const DESKTOP_AUTO_UPDATE_ENV: &str = "DSH_DESKTOP_AUTO_UPDATE_ENV";
pub const DESKTOP_PACKAGE_WORKFLOW_MAC_ARM64: &str = ".github/workflows/macos-package.yml";
pub const DESKTOP_PACKAGE_WORKFLOW_MAC_X64: &str = ".github/workflows/macos-intel-package.yml";
pub const DESKTOP_PACKAGE_WORKFLOW_WIN_X64: &str = ".github/workflows/windows-package.yml";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopAutoUpdateConfig {
    pub environment: DesktopPublishPreset,
    pub channel: DesktopUpdateChannel,
    pub target: DesktopAutoUpdateTarget,
    pub origin: String,
    pub public_url: String,
    pub key_prefix: String,
    pub binary_key_prefix: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopUploadConfig {
    pub environment: DesktopPublishPreset,
    pub channel: DesktopUpdateChannel,
    pub target: DesktopAutoUpdateTarget,
    pub origin: String,
    pub public_url: String,
    pub key_prefix: String,
    pub binary_key_prefix: String,
    pub bucket: String,
    pub secret_id_env_name: String,
    pub secret_key_env_name: String,
}

struct Deployment {
    origin_env_name: Option<&'static str>,
    fixed_origin: Option<&'static str>,
    bucket_env_name: &'static str,
    secret_id_env_name: &'static str,
    secret_key_env_name: &'static str,
}

const TEST_DEPLOYMENT: Deployment = Deployment {
    origin_env_name: Some("DOWNLOAD_TEST_ORIGIN"),
    fixed_origin: None,
    bucket_env_name: "DOWNLOAD_TEST_COS_BUCKET",
    secret_id_env_name: "DOWNLOAD_TEST_COS_SECRET_ID",
    secret_key_env_name: "DOWNLOAD_TEST_COS_SECRET_KEY",
};

const PRODUCTION_DEPLOYMENT: Deployment = Deployment {
    origin_env_name: None,
    fixed_origin: Some("https://download.deepseek.com"),
    bucket_env_name: "DOWNLOAD_PROD_COS_BUCKET",
    secret_id_env_name: "DOWNLOAD_PROD_COS_SECRET_ID",
    secret_key_env_name: "DOWNLOAD_PROD_COS_SECRET_KEY",
};

fn deployment(environment: DesktopPublishPreset) -> &'static Deployment {
    match environment {
        DesktopPublishPreset::Test => &TEST_DEPLOYMENT,
        DesktopPublishPreset::Production => &PRODUCTION_DEPLOYMENT,
    }
}

/// Resolve the channel embedded in the installer; omitted local settings retain nightly.
pub fn resolve_desktop_update_channel(env: &Environment) -> Result<DesktopUpdateChannel> {
    let channel = env
        .get("DSH_DESKTOP_UPDATE_CHANNEL")
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .unwrap_or("nightly");
    match channel {
        "nightly" => Ok(DesktopUpdateChannel::Nightly),
        "stable" => Ok(DesktopUpdateChannel::Stable),
        _ => Err(anyhow!("desktop auto-update: invalid update channel")),
    }
}

/// Name the fixed installer object shared by uploading and cache refresh.
pub fn desktop_latest_installer_filename(target: DesktopAutoUpdateTarget) -> String {
    let windows = target == DesktopAutoUpdateTarget::WinX64;
    format!(
        "dsh-latest-{}-{}.{}",
        if windows { "windows" } else { "macos" },
        if target == DesktopAutoUpdateTarget::MacArm64 {
            "arm64"
        } else {
            "x64"
        },
        if windows { "exe" } else { "dmg" }
    )
}

/// Resolve the production website installer URL shared by approval, upload and purge.
pub fn desktop_website_installer_url(target: DesktopAutoUpdateTarget) -> String {
    format!(
        "{}/desktop/{}",
        PRODUCTION_DEPLOYMENT.fixed_origin.unwrap_or_default(),
        desktop_latest_installer_filename(target)
    )
}

/// Resolve the update deployment, defaulting local release work to test.
pub fn resolve_desktop_auto_update_environment(env: &Environment) -> Result<DesktopPublishPreset> {
    let value = env
        .get(DESKTOP_AUTO_UPDATE_ENV)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .unwrap_or("test");
    match value {
        "test" => Ok(DesktopPublishPreset::Test),
        "production" => Ok(DesktopPublishPreset::Production),
        _ => Err(anyhow!(
            "desktop auto-update: {DESKTOP_AUTO_UPDATE_ENV} must be \"test\" or \"production\""
        )),
    }
}

/// Resolve one supported platform and architecture to its update directory.
pub fn resolve_desktop_auto_update_target(
    platform: &str,
    arch: &str,
) -> Result<DesktopAutoUpdateTarget> {
    let os = match platform {
        "darwin" => "mac",
        "win32" => "win",
        other => other,
    };
    let target = format!("{os}-{arch}");
    DesktopAutoUpdateTarget::from_str(&target)
        .ok_or_else(|| anyhow!("desktop auto-update: unsupported target {target}"))
}

/// Return the local completion record filename for one packaged target.
pub fn desktop_build_record_filename(target: DesktopAutoUpdateTarget) -> String {
    format!("{target}-release.json")
}

pub(crate) fn valid_semver(version: &str) -> bool {
    semver::Version::parse(version).is_ok()
}

/// Return the electron-builder channel metadata filename for an application version.
pub fn desktop_update_metadata_filename(
    version: &str,
    platform: &str,
    channel: DesktopUpdateChannel,
) -> Result<String> {
    if !valid_semver(version) {
        return Err(anyhow!(
            "desktop auto-update: invalid Desktop version {}",
            dsh_prelude::serde_json::to_string(version).unwrap_or_else(|_| version.to_string())
        ));
    }
    if platform != "darwin" && platform != "win32" {
        return Err(anyhow!(
            "desktop auto-update: unsupported metadata platform {platform}"
        ));
    }
    Ok(format!(
        "{}{}.yml",
        channel.as_str(),
        if platform == "darwin" { "-mac" } else { "" }
    ))
}

/// Read one required release setting without accepting whitespace-only values.
pub fn required_environment_value(env: &Environment, name: &str) -> Result<String> {
    let value = env.get(name).map(|v| v.trim()).unwrap_or("");
    if value.is_empty() {
        return Err(anyhow!(
            "desktop auto-update: {name} must be set to a non-empty value"
        ));
    }
    Ok(value.to_string())
}

/// Normalize an HTTPS origin and reject paths or credentials.
fn https_origin(value: &str, name: &str) -> Result<String> {
    let parsed = url::Url::parse(value)
        .map_err(|_| anyhow!("desktop auto-update: {name} must be an absolute HTTPS origin"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(anyhow!(
            "desktop auto-update: {name} must be an absolute HTTPS origin without a path, credentials, query, or fragment"
        ));
    }
    let mut origin = format!(
        "{}://{}",
        parsed.scheme(),
        parsed.host_str().unwrap_or_default()
    );
    if let Some(port) = parsed.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    Ok(origin)
}

/// Resolve the public updater URL and object prefixes for one release target.
pub fn resolve_desktop_auto_update_config(
    env: &Environment,
    platform: &str,
    arch: &str,
) -> Result<DesktopAutoUpdateConfig> {
    let channel = resolve_desktop_update_channel(env)?;
    let environment = resolve_desktop_auto_update_environment(env)?;
    let target = resolve_desktop_auto_update_target(platform, arch)?;
    let selected = deployment(environment);
    let origin = if let Some(origin) = selected.fixed_origin {
        origin.to_string()
    } else {
        let origin_env_name = selected
            .origin_env_name
            .ok_or_else(|| anyhow!("desktop auto-update: selected deployment has no origin"))?;
        https_origin(
            &required_environment_value(env, origin_env_name)?,
            origin_env_name,
        )?
    };
    let mut release_prefix = "dsh-desk".to_string();
    if environment == DesktopPublishPreset::Test {
        let release_id = required_environment_value(env, "DOWNLOAD_TEST_RELEASE_ID")?;
        if release_id.len() != 32
            || !release_id
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(anyhow!(
                "desktop auto-update: DOWNLOAD_TEST_RELEASE_ID must contain 32 lowercase hexadecimal characters"
            ));
        }
        release_prefix.push('/');
        release_prefix.push_str(&release_id);
    }
    let key_prefix = format!("{release_prefix}/feeds/{target}");
    Ok(DesktopAutoUpdateConfig {
        environment,
        channel,
        target,
        binary_key_prefix: format!(
            "{release_prefix}/bin/{target}{}",
            if channel == DesktopUpdateChannel::Stable {
                "/stable"
            } else {
                ""
            }
        ),
        public_url: format!("{origin}/{key_prefix}/"),
        origin,
        key_prefix,
    })
}

/// Resolve the public updater URL and private COS destination for one upload target.
pub fn resolve_desktop_upload_config(
    env: &Environment,
    platform: &str,
    arch: &str,
) -> Result<DesktopUploadConfig> {
    let update = resolve_desktop_auto_update_config(env, platform, arch)?;
    let selected = deployment(update.environment);
    Ok(DesktopUploadConfig {
        environment: update.environment,
        channel: update.channel,
        target: update.target,
        origin: update.origin,
        public_url: update.public_url,
        key_prefix: update.key_prefix,
        binary_key_prefix: update.binary_key_prefix,
        bucket: required_environment_value(env, selected.bucket_env_name)?,
        secret_id_env_name: selected.secret_id_env_name.to_string(),
        secret_key_env_name: selected.secret_key_env_name.to_string(),
    })
}

pub fn process_env() -> Environment {
    std::env::vars().collect::<HashMap<_, _>>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(entries: &[(&str, &str)]) -> Environment {
        entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn resolves_test_prefixes() {
        let id = "0123456789abcdef0123456789abcdef";
        let config = resolve_desktop_auto_update_config(
            &env(&[
                ("DOWNLOAD_TEST_ORIGIN", "https://updates.example.com/"),
                ("DOWNLOAD_TEST_RELEASE_ID", id),
            ]),
            "darwin",
            "arm64",
        )
        .unwrap();
        assert_eq!(config.key_prefix, format!("dsh-desk/{id}/feeds/mac-arm64"));
        assert_eq!(
            config.public_url,
            format!("https://updates.example.com/dsh-desk/{id}/feeds/mac-arm64/")
        );
        assert_eq!(
            config.binary_key_prefix,
            format!("dsh-desk/{id}/bin/mac-arm64")
        );
    }

    #[test]
    fn rejects_invalid_values() {
        assert!(
            resolve_desktop_auto_update_environment(&env(&[(DESKTOP_AUTO_UPDATE_ENV, "staging")]))
                .is_err()
        );
        assert!(resolve_desktop_auto_update_target("linux", "x64").is_err());
        assert!(
            desktop_update_metadata_filename(
                "not-a-version",
                "darwin",
                DesktopUpdateChannel::Nightly
            )
            .is_err()
        );
    }
}
