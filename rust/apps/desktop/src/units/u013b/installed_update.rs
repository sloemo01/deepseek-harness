//! Installed-update qualification packaging guards and COS key policy.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use regex::Regex;

/// Public refusal without credential values or incident-record contents.
#[derive(Debug)]
pub struct InstalledUpdateSigningHoldError;

impl std::fmt::Display for InstalledUpdateSigningHoldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("installed update: signing interlock exists; administrator-reviewed recovery is required; do not clear it or retry automatically")
    }
}
impl std::error::Error for InstalledUpdateSigningHoldError {}

pub fn installed_update_signing_state_file(home: &Path) -> PathBuf {
    home.join(".dsh-desktop-signing/attempt.json")
}

/// Reject a retained or active hardware attempt without reading or changing it.
pub fn assert_installed_update_signing_clear(
    state_file: &Path,
) -> Result<(), InstalledUpdateSigningHoldError> {
    if state_file.exists() {
        Err(InstalledUpdateSigningHoldError)
    } else {
        Ok(())
    }
}

const SIGNING_FIELDS: [&str; 4] = [
    "DSH_DESKTOP_WINDOWS_CER_FILE",
    "DSH_DESKTOP_WINDOWS_SIGNTOOL",
    "DSH_DESKTOP_WINDOWS_KEY_CONTAINER",
    "DSH_DESKTOP_WINDOWS_TOKEN_PIN",
];

/// Restrict builder children to ordinary tool settings and the four file-owned signing inputs.
pub fn installed_update_packaging_environment(
    environment: &HashMap<String, String>,
) -> HashMap<String, String> {
    let secret = Regex::new(r"(?i)KEY|SECRET|TOKEN|PASSWORD|^NODE_OPTIONS$|^NODE_PATH$").unwrap();
    environment
        .iter()
        .filter(|(name, _)| SIGNING_FIELDS.contains(&name.as_str()) || !secret.is_match(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Exact Windows qualification object namespace enforced before any network operation.
pub fn installed_update_cos_key_allowed(key: &str) -> bool {
    Regex::new(
        r"^dsh-desk/(?:bin|feeds)/qualification/[a-f0-9]{24}/win-x64/[A-Za-z0-9][A-Za-z0-9._-]*$",
    )
    .unwrap()
    .is_match(key)
}

pub const INSTALLED_UPDATE_COS_BUCKET: &str = "bj-toc-download-test-1320056602";
pub const INSTALLED_UPDATE_ORIGIN: &str = "https://download-test.deepseek.com";

/// Validate complete fixed test upload settings without exposing credentials.
pub fn validate_installed_update_cos_environment(
    environment: &HashMap<String, String>,
) -> Result<(), String> {
    let nonempty = |name| {
        environment
            .get(name)
            .is_some_and(|value| !value.trim().is_empty())
    };
    if environment
        .get("DSH_DESKTOP_AUTO_UPDATE_ENV")
        .map(String::as_str)
        != Some("test")
        || environment.get("DOWNLOAD_TEST_ORIGIN").map(String::as_str)
            != Some(INSTALLED_UPDATE_ORIGIN)
        || environment
            .get("DOWNLOAD_TEST_COS_BUCKET")
            .map(String::as_str)
            != Some(INSTALLED_UPDATE_COS_BUCKET)
        || !nonempty("DOWNLOAD_TEST_COS_SECRET_ID")
        || !nonempty("DOWNLOAD_TEST_COS_SECRET_KEY")
    {
        return Err("installed update: complete test upload settings are required".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_namespace_and_environment_scrubbing() {
        assert!(installed_update_cos_key_allowed(
            "dsh-desk/bin/qualification/0123456789abcdef01234567/win-x64/file.exe"
        ));
        assert!(!installed_update_cos_key_allowed(
            "dsh-desk/bin/qualification/0123456789abcdef01234567/mac-x64/file.exe"
        ));
        let env = HashMap::from([
            ("NORMAL".to_string(), "keep".to_string()),
            ("TOKEN_VALUE".to_string(), "drop".to_string()),
            (
                "DSH_DESKTOP_WINDOWS_TOKEN_PIN".to_string(),
                "keep".to_string(),
            ),
        ]);
        let scrubbed = installed_update_packaging_environment(&env);
        assert_eq!(scrubbed.get("NORMAL").unwrap(), "keep");
        assert_eq!(
            scrubbed.get("DSH_DESKTOP_WINDOWS_TOKEN_PIN").unwrap(),
            "keep"
        );
        assert!(!scrubbed.contains_key("TOKEN_VALUE"));
    }
}
