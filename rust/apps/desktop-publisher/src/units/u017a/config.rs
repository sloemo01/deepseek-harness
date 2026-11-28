use std::path::Path;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::serde_json::Value;

use crate::units::u017a::failure::InvalidDataError;
use crate::units::u017a::types::{
    DesktopCosCredentials, DesktopGithubAppPublishConfig, DesktopMacOsPublishConfig,
    DesktopPublishConfig, DesktopPublishPreset, DesktopWindowsPublishConfig,
};

fn invalid(path: &str, code: &str) -> dsh_prelude::anyhow::Error {
    InvalidDataError::new(path, code).into()
}

fn single_line(value: &str) -> bool {
    !value.is_empty() && !value.contains('\r') && !value.contains('\n') && !value.contains('\0')
}

fn object<'a>(
    value: &'a Value,
    path: &str,
) -> Result<&'a dsh_prelude::serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| invalid(path, "invalid_type"))
}

fn required_string<'a>(
    map: &'a dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
) -> Result<&'a str> {
    map.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(name, "invalid_type"))
}

fn optional_object<'a>(
    map: &'a dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
) -> Result<Option<&'a dsh_prelude::serde_json::Map<String, Value>>> {
    match map.get(name) {
        None => Ok(None),
        Some(value) => value
            .as_object()
            .map(Some)
            .ok_or_else(|| invalid(name, "invalid_type")),
    }
}

fn reject_unknown(
    map: &dsh_prelude::serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<()> {
    if let Some(name) = map.keys().find(|name| !allowed.contains(&name.as_str())) {
        return Err(invalid(name, "unrecognized_keys"));
    }
    Ok(())
}

fn validate_single_line(value: &str, path: &str) -> Result<()> {
    if !single_line(value) {
        return Err(invalid(path, "too_small"));
    }
    Ok(())
}

fn validate_absolute(value: &str, path: &str) -> Result<()> {
    validate_single_line(value, path)?;
    if !Path::new(value).is_absolute() {
        return Err(invalid(path, "custom"));
    }
    Ok(())
}

fn https_origin(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
}

/// Validate public machine publication configuration with the same strict shape as the TypeScript schema.
pub fn parse_desktop_publish_config(value: &Value) -> Result<DesktopPublishConfig> {
    let root = object(value, "")?;
    reject_unknown(
        root,
        &[
            "bucket",
            "origin",
            "credentialsFile",
            "edgeOneZoneId",
            "macOS",
            "windows",
            "githubApp",
        ],
    )?;
    let bucket = required_string(root, "bucket")?;
    let bucket_valid = {
        let Some((name, appid)) = bucket.rsplit_once('-') else {
            return Err(invalid("bucket", "invalid_string"));
        };
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !appid.is_empty()
            && appid.chars().all(|c| c.is_ascii_digit())
    };
    if !bucket_valid {
        return Err(invalid("bucket", "invalid_string"));
    }
    let origin = required_string(root, "origin")?;
    if !https_origin(origin) {
        return Err(invalid("origin", "invalid_string"));
    }
    let credentials_file = required_string(root, "credentialsFile")?;
    validate_absolute(credentials_file, "credentialsFile")?;
    let edge_one_zone_id = match root.get("edgeOneZoneId") {
        None => None,
        Some(value) => {
            let zone = value
                .as_str()
                .ok_or_else(|| invalid("edgeOneZoneId", "invalid_type"))?;
            if !zone.starts_with("zone-")
                || zone.len() <= 5
                || !zone[5..]
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            {
                return Err(invalid("edgeOneZoneId", "invalid_string"));
            }
            Some(zone.to_string())
        }
    };
    let mac_os = if let Some(value) = optional_object(root, "macOS")? {
        reject_unknown(value, &["signingIdentity", "teamId"])?;
        let signing_identity = required_string(value, "signingIdentity")?;
        if signing_identity.is_empty() {
            return Err(invalid("macOS.signingIdentity", "too_small"));
        }
        let team_id = required_string(value, "teamId")?;
        if team_id.len() != 10
            || !team_id
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return Err(invalid("macOS.teamId", "invalid_string"));
        }
        Some(DesktopMacOsPublishConfig {
            signing_identity: signing_identity.to_string(),
            team_id: team_id.to_string(),
        })
    } else {
        None
    };
    let windows = if let Some(value) = optional_object(root, "windows")? {
        reject_unknown(value, &["certificateThumbprint"])?;
        let thumbprint = required_string(value, "certificateThumbprint")?;
        if thumbprint.len() != 40 || !thumbprint.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("windows.certificateThumbprint", "invalid_string"));
        }
        Some(DesktopWindowsPublishConfig {
            certificate_thumbprint: thumbprint.to_string(),
        })
    } else {
        None
    };
    let github_app = if let Some(value) = optional_object(root, "githubApp")? {
        reject_unknown(value, &["clientId", "privateKeyFile"])?;
        let client_id = required_string(value, "clientId")?;
        validate_single_line(client_id, "githubApp.clientId")?;
        let private_key_file = required_string(value, "privateKeyFile")?;
        validate_absolute(private_key_file, "githubApp.privateKeyFile")?;
        Some(DesktopGithubAppPublishConfig {
            client_id: client_id.to_string(),
            private_key_file: private_key_file.to_string(),
        })
    } else {
        None
    };
    Ok(DesktopPublishConfig {
        bucket: bucket.to_string(),
        origin: origin.to_string(),
        credentials_file: credentials_file.to_string(),
        edge_one_zone_id,
        mac_os,
        windows,
        github_app,
    })
}

/// Read one named deployment without opening referenced credential files.
pub async fn read_desktop_publish_config(
    config_root: &str,
    preset: DesktopPublishPreset,
) -> Result<DesktopPublishConfig> {
    if !Path::new(config_root).is_absolute() {
        return Err(anyhow!(
            "desktop publish: configuration root must be absolute"
        ));
    }
    let path = Path::new(config_root)
        .join("publishing")
        .join(format!("{preset}.json"));
    let contents = dsh_prelude::tokio::fs::read_to_string(path).await?;
    let json: Value = dsh_prelude::serde_json::from_str(&contents)?;
    let config = parse_desktop_publish_config(&json)?;
    if preset == DesktopPublishPreset::Production
        && (config.origin != "https://download.deepseek.com" || config.github_app.is_none())
    {
        return Err(anyhow!(
            "desktop publish: production requires its fixed origin and GitHub App configuration"
        ));
    }
    Ok(config)
}

/// Read upload credentials only after authorization and local validation have passed.
pub async fn read_desktop_upload_credentials(
    config: &DesktopPublishConfig,
) -> Result<DesktopCosCredentials> {
    let read = async {
        let contents = dsh_prelude::tokio::fs::read_to_string(&config.credentials_file).await?;
        let value: Value = dsh_prelude::serde_json::from_str(&contents)?;
        let map = object(&value, "")?;
        reject_unknown(map, &["secretId", "secretKey"])?;
        let secret_id = required_string(map, "secretId")?;
        let secret_key = required_string(map, "secretKey")?;
        if secret_id.is_empty() || secret_key.is_empty() {
            return Err(invalid("secretId", "too_small"));
        }
        Ok::<DesktopCosCredentials, dsh_prelude::anyhow::Error>(DesktopCosCredentials {
            secret_id: secret_id.to_string(),
            secret_key: secret_key.to_string(),
        })
    };
    read.await.map_err(|_| {
        anyhow!("desktop publish: cannot read valid upload credentials from the configured file")
    })
}

/// Require the configured EdgeOne destination before website upload or cache recovery.
pub fn require_desktop_edge_one_zone_id(config: &DesktopPublishConfig) -> Result<String> {
    config.edge_one_zone_id.clone().ok_or_else(|| {
        anyhow!("website publication: configure edgeOneZoneId in publishing/production.json before uploading")
    })
}
