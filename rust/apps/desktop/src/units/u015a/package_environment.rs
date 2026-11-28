//! Rust port of `apps/desktop/scripts/desktop-package-environment.mjs`: select local test
//! defaults or platform release settings without changing the caller's environment.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::dotenv::read_desktop_package_settings;

/// Case-insensitive ambient release setting names stripped from inherited environments.
pub fn is_ambient_release_setting(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if upper.starts_with("APPLE_") || upper.starts_with("CSC_") || upper.starts_with("WIN_CSC_") {
        return true;
    }
    if upper.starts_with("DOWNLOAD_TEST_") || upper.starts_with("DOWNLOAD_PROD_") {
        return true;
    }
    if let Some(rest) = upper.strip_prefix("DSH_DESKTOP_") {
        return matches!(rest, "APP_ID" | "AUTO_UPDATE_ENV")
            || rest.starts_with("MANDATORY_UPDATE_")
            || rest.starts_with("WINDOWS_")
            || rest.starts_with("MACOS_");
    }
    false
}

fn is_shared_setting(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("DSH_DESKTOP_") {
        if matches!(rest, "APP_ID" | "AUTO_UPDATE_ENV" | "NPM_REGISTRY") {
            return true;
        }
        if let Some(update) = rest.strip_prefix("MANDATORY_UPDATE_") {
            return matches!(update, "CONFIG" | "TEST_ORIGIN" | "PROD_ORIGIN");
        }
    }
    if name == "DOWNLOAD_TEST_RELEASE_ID" || name == "DOWNLOAD_PROD_EO_ZONE_ID" {
        return true;
    }
    for prefix in ["DOWNLOAD_TEST_", "DOWNLOAD_PROD_"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return matches!(
                rest,
                "ORIGIN" | "COS_BUCKET" | "COS_SECRET_ID" | "COS_SECRET_KEY"
            );
        }
    }
    false
}

fn is_windows_setting(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("DSH_DESKTOP_WINDOWS_") else {
        return false;
    };
    matches!(
        rest,
        "CER_FILE"
            | "SIGNTOOL"
            | "KEY_CONTAINER"
            | "TOKEN_PIN"
            | "SIGNATURE_CACHE_DIR"
            | "SIGNATURE_CACHE_CONCURRENCY"
            | "PACK_CONCURRENCY"
            | "COMPRESSION_LEVEL"
    )
}

fn is_macos_setting(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("DSH_DESKTOP_MACOS_") {
        return matches!(
            rest,
            "SIGNING_IDENTITY"
                | "TEAM_ID"
                | "SIGNATURE_CACHE_DIR"
                | "PACK_CONCURRENCY"
                | "ZIP_COMPRESSION_LEVEL"
                | "DOWNLOAD_PROXY"
                | "NOTARIZATION_PROXY"
        );
    }
    if let Some(rest) = name.strip_prefix("APPLE_") {
        return matches!(
            rest,
            "API_KEY"
                | "API_KEY_ID"
                | "API_ISSUER"
                | "ID"
                | "APP_SPECIFIC_PASSWORD"
                | "TEAM_ID"
                | "KEYCHAIN"
                | "KEYCHAIN_PROFILE"
        );
    }
    matches!(name, "CSC_LINK" | "CSC_KEY_PASSWORD")
}

fn is_windows_public_setting(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("DSH_DESKTOP_WINDOWS_") else {
        return false;
    };
    matches!(
        rest,
        "SIGNATURE_CACHE_DIR"
            | "SIGNATURE_CACHE_CONCURRENCY"
            | "PACK_CONCURRENCY"
            | "COMPRESSION_LEVEL"
    )
}

fn is_macos_public_setting(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("DSH_DESKTOP_MACOS_") else {
        return false;
    };
    matches!(
        rest,
        "SIGNATURE_CACHE_DIR"
            | "PACK_CONCURRENCY"
            | "ZIP_COMPRESSION_LEVEL"
            | "DOWNLOAD_PROXY"
            | "NOTARIZATION_PROXY"
    )
}

fn is_windows_signing_secret(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("DSH_DESKTOP_WINDOWS_") else {
        return false;
    };
    matches!(
        rest,
        "CER_FILE" | "SIGNTOOL" | "KEY_CONTAINER" | "TOKEN_PIN"
    )
}

fn is_preset_shared_setting(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("DSH_DESKTOP_") {
        if matches!(rest, "APP_ID" | "AUTO_UPDATE_ENV" | "NPM_REGISTRY") {
            return true;
        }
        if let Some(update) = rest.strip_prefix("MANDATORY_UPDATE_") {
            return matches!(update, "CONFIG" | "TEST_ORIGIN" | "PROD_ORIGIN");
        }
    }
    matches!(name, "DOWNLOAD_TEST_ORIGIN" | "DOWNLOAD_TEST_RELEASE_ID")
}

pub type Environment = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackagePlatform {
    Win32,
    Darwin,
}

impl PackagePlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Win32 => "win32",
            Self::Darwin => "darwin",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PackageEnvironmentOptions {
    pub unsigned: bool,
    pub prepare_only: bool,
}

/// Select local macOS test defaults without reading dotenv files or inheriting release settings.
pub fn local_macos_package_environment(environment: &Environment) -> Environment {
    let mut out: Environment = environment
        .iter()
        .filter(|(name, _)| !is_ambient_release_setting(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    out.insert(
        "DSH_DESKTOP_APP_ID".to_string(),
        "com.deepseek.harness".to_string(),
    );
    out.insert("DSH_DESKTOP_UNSIGNED".to_string(), "1".to_string());
    out
}

type EnvResult<T> = Result<T, String>;

/// Read a machine preset when selected, otherwise the target's required dotenv; no ambient
/// release fallback. See the oracle file for the override contract, which this port follows
/// exactly: compression overrides, preset deployment matching, secrets-file loading, and the
/// test-release-id override rules.
pub fn load_desktop_package_environment(
    platform: PackagePlatform,
    environment: &Environment,
    app_root: &Path,
    options: PackageEnvironmentOptions,
) -> EnvResult<Environment> {
    let compression = environment.get("PACKAGE_WINDOWS_COMPRESSION_LEVEL");
    if let Some(value) = compression {
        if !value.is_empty() {
            if platform != PackagePlatform::Win32 || !matches!(value.as_str(), "3" | "7") {
                return Err(
                    "desktop package: PACKAGE_WINDOWS_COMPRESSION_LEVEL requires Windows and a choice of 3 or 7"
                        .to_string(),
                );
            }
        }
    }
    let zip_compression = environment.get("PACKAGE_MACOS_ZIP_COMPRESSION_LEVEL");
    if let Some(value) = zip_compression {
        if platform != PackagePlatform::Darwin {
            return Err(
                "desktop package: PACKAGE_MACOS_ZIP_COMPRESSION_LEVEL requires macOS".to_string(),
            );
        }
        if !matches!(value.as_str(), "3" | "7") {
            return Err("desktop package: workflow ZIP compression must be 3 or 7".to_string());
        }
    }
    let preset = environment.get("DSH_PACKAGING_PRESET");
    let mut path: PathBuf = app_root.join(match platform {
        PackagePlatform::Win32 => ".env.windows",
        PackagePlatform::Darwin => ".env.macos",
    });
    if let Some(preset) = preset {
        if preset != "test" && preset != "production" {
            return Err("desktop package: preset must be test or production".to_string());
        }
        let root = environment
            .get("DSH_PACKAGING_CONFIG_DIR")
            .cloned()
            .unwrap_or_default();
        let root_path = PathBuf::from(&root);
        if root.is_empty() || !root_path.is_absolute() {
            return Err(
                "desktop package: DSH_PACKAGING_CONFIG_DIR must be an absolute directory"
                    .to_string(),
            );
        }
        path = root_path.join("presets").join(format!("{preset}.env"));
    }
    let accepts = |name: &str| {
        if preset.is_none() {
            is_shared_setting(name)
                || match platform {
                    PackagePlatform::Win32 => is_windows_setting(name),
                    PackagePlatform::Darwin => is_macos_setting(name),
                }
        } else {
            is_preset_shared_setting(name)
                || match platform {
                    PackagePlatform::Win32 => is_windows_public_setting(name),
                    PackagePlatform::Darwin => is_macos_public_setting(name),
                }
        }
    };
    let mut settings = read_desktop_package_settings(&path, accepts)?;
    if let Some(preset_value) = preset {
        if settings
            .get("DSH_DESKTOP_AUTO_UPDATE_ENV")
            .map(String::as_str)
            != Some(preset_value.as_str())
        {
            return Err("desktop package: preset deployment must match its name".to_string());
        }
        if !options.unsigned && (platform == PackagePlatform::Darwin || !options.prepare_only) {
            let filename = match platform {
                PackagePlatform::Win32 => "windows-signing.env",
                PackagePlatform::Darwin => "macos-signing.env",
            };
            let secrets_path = path
                .parent()
                .and_then(Path::parent)
                .unwrap_or_else(|| Path::new("."))
                .join("secrets")
                .join(filename);
            let secret_accepts = |name: &str| match platform {
                PackagePlatform::Win32 => is_windows_signing_secret(name),
                PackagePlatform::Darwin => is_macos_setting(name) && !is_macos_public_setting(name),
            };
            let secrets = read_desktop_package_settings(&secrets_path, secret_accepts)?;
            settings.extend(secrets);
        }
    }
    if let Some(value) = compression {
        if !value.is_empty() {
            settings.insert(
                "DSH_DESKTOP_WINDOWS_COMPRESSION_LEVEL".to_string(),
                value.clone(),
            );
        }
    }
    if let Some(value) = zip_compression {
        settings.insert(
            "DSH_DESKTOP_MACOS_ZIP_COMPRESSION_LEVEL".to_string(),
            value.clone(),
        );
    }
    let release_id = environment
        .get("PACKAGE_TEST_RELEASE_ID")
        .map(|v| v.trim().to_string());
    if let Some(release_id) = release_id.filter(|v| !v.is_empty()) {
        if preset.map(String::as_str) != Some("test") {
            return Err(
                "desktop package: test release ID override requires the test preset".to_string(),
            );
        }
        let valid = release_id.len() == 32
            && release_id
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        if !valid {
            return Err(
                "desktop package: test release ID must contain 32 lowercase hexadecimal characters"
                    .to_string(),
            );
        }
        settings.insert("DOWNLOAD_TEST_RELEASE_ID".to_string(), release_id);
    }
    let mut out: Environment = environment
        .iter()
        .filter(|(name, _)| !is_ambient_release_setting(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    out.extend(settings);
    if let Some(channel) = environment.get("DSH_DESKTOP_UPDATE_CHANNEL") {
        out.insert("DSH_DESKTOP_UPDATE_CHANNEL".to_string(), channel.clone());
    }
    if let Some(preset_value) = preset {
        out.insert("DSH_PACKAGING_PRESET".to_string(), preset_value.clone());
    }
    Ok(out)
}

/// Require a setting to identify a readable local file.
pub fn require_readable_file(environment: &Environment, name: &str) -> EnvResult<()> {
    let valid = environment
        .get(name)
        .map(|path| {
            let metadata = std::fs::metadata(path);
            match metadata {
                Ok(meta) => meta.is_file() && std::fs::File::open(path).is_ok(),
                Err(_) => false,
            }
        })
        .unwrap_or(false);
    if !valid {
        return Err(format!(
            "desktop package: {name} must identify a readable local file"
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct PackageTarget {
    pub platform: PackagePlatform,
    pub arch: &'static str,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ValidatePackageOptions {
    pub unsigned: bool,
    pub prepare_only: bool,
    pub skip_notarization: bool,
}

/// External release resolvers owned by sibling migration units. The oracle validation
/// delegates to these in a fixed sequence; integration supplies the real implementations.
pub trait PackageEnvironmentResolvers {
    fn resolve_target_build_paths(
        &self,
        environment: &Environment,
        target: PackageTarget,
    ) -> EnvResult<()>;
    fn resolve_app_id(&self, environment: &Environment) -> EnvResult<()>;
    fn resolve_npm_registry(&self, environment: &Environment) -> EnvResult<()>;
    fn resolve_policy_environment(&self, environment: &Environment) -> EnvResult<()>;
    fn resolve_macos_package_settings(&self, environment: &Environment) -> EnvResult<()>;
    fn resolve_windows_package_settings(&self, environment: &Environment) -> EnvResult<()>;
    fn resolve_auto_update_config(
        &self,
        environment: &Environment,
        target: PackageTarget,
    ) -> EnvResult<()>;
    fn create_windows_token_signer(&self, environment: &Environment) -> EnvResult<()>;
    fn resolve_windows_signature_cache_directory(&self, environment: &Environment)
    -> EnvResult<()>;
    fn validate_macos_signature_cache_directory(&self, directory: &str) -> EnvResult<()>;
    fn resolve_macos_signing_environment(&self, environment: &Environment) -> EnvResult<()>;
    /// Returns the resolved notarization strategy field names present, mirroring the shape
    /// of `resolveMacOSNotarizationEnvironment`: `api-key`, `keychain`, or `apple-id`.
    fn resolve_macos_notarization_environment(
        &self,
        environment: &Environment,
    ) -> EnvResult<MacOSNotarizationKind>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacOSNotarizationKind {
    AppleId,
    ApiKey,
    Keychain,
}

/// Validate the packaging mode before preparation without invoking a token or Apple's
/// services. Self-contained checks (notarization strategy exclusivity, readable credential
/// files, CSC key password) run exactly as in the oracle; resolver steps dispatch through
/// the supplied integration hook in oracle order.
pub fn validate_desktop_package_environment(
    environment: &Environment,
    target: PackageTarget,
    options: ValidatePackageOptions,
    resolvers: &dyn PackageEnvironmentResolvers,
) -> EnvResult<()> {
    resolvers.resolve_target_build_paths(environment, target)?;
    resolvers.resolve_app_id(environment)?;
    resolvers.resolve_npm_registry(environment)?;
    if target.platform != PackagePlatform::Darwin || !options.unsigned {
        resolvers.resolve_policy_environment(environment)?;
    }
    match target.platform {
        PackagePlatform::Darwin => resolvers.resolve_macos_package_settings(environment)?,
        PackagePlatform::Win32 => resolvers.resolve_windows_package_settings(environment)?,
    }
    if options.unsigned {
        return Ok(());
    }
    if !options.prepare_only {
        resolvers.resolve_auto_update_config(environment, target)?;
    }
    if target.platform == PackagePlatform::Win32 {
        if !options.prepare_only {
            resolvers.create_windows_token_signer(environment)?;
            resolvers.resolve_windows_signature_cache_directory(environment)?;
        }
    } else {
        if let Some(directory) = environment.get("DSH_DESKTOP_MACOS_SIGNATURE_CACHE_DIR") {
            resolvers.validate_macos_signature_cache_directory(directory)?;
        }
        resolvers.resolve_macos_signing_environment(environment)?;
        if !options.skip_notarization {
            let strategies: [&[&str]; 3] = [
                &["APPLE_ID", "APPLE_APP_SPECIFIC_PASSWORD", "APPLE_TEAM_ID"],
                &["APPLE_API_KEY", "APPLE_API_KEY_ID", "APPLE_API_ISSUER"],
                &["APPLE_KEYCHAIN_PROFILE", "APPLE_KEYCHAIN"],
            ];
            let configured = strategies
                .iter()
                .filter(|names| names.iter().any(|name| environment.contains_key(*name)))
                .count();
            if configured > 1 {
                return Err(
                    "desktop package: configure exactly one macOS notarization strategy; comment out the other strategies"
                        .to_string(),
                );
            }
            match resolvers.resolve_macos_notarization_environment(environment)? {
                MacOSNotarizationKind::ApiKey => {
                    require_readable_file(environment, "APPLE_API_KEY")?
                }
                MacOSNotarizationKind::Keychain => {
                    require_readable_file(environment, "APPLE_KEYCHAIN")?
                }
                MacOSNotarizationKind::AppleId => {}
            }
        }
        require_readable_file(environment, "CSC_LINK")?;
        if !environment.contains_key("CSC_KEY_PASSWORD") {
            return Err(
                "desktop package: CSC_KEY_PASSWORD must be set to the p12 export password (use an explicit empty value for an unencrypted p12)"
                    .to_string(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Environment {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn local_macos_environment_strips_release_settings() {
        let input = env(&[
            ("DSH_DESKTOP_APP_ID", "com.example.other"),
            ("APPLE_ID", "a@b.c"),
            ("PATH", "/usr/bin"),
            ("CSC_LINK", "/tmp/x"),
        ]);
        let out = local_macos_package_environment(&input);
        assert_eq!(
            out.get("DSH_DESKTOP_APP_ID").unwrap(),
            "com.deepseek.harness"
        );
        assert_eq!(out.get("DSH_DESKTOP_UNSIGNED").unwrap(), "1");
        assert!(!out.contains_key("APPLE_ID"));
        assert!(!out.contains_key("CSC_LINK"));
        assert_eq!(out.get("PATH").unwrap(), "/usr/bin");
    }

    #[test]
    fn windows_compression_requires_win32() {
        let input = env(&[("PACKAGE_WINDOWS_COMPRESSION_LEVEL", "5")]);
        let error = load_desktop_package_environment(
            PackagePlatform::Win32,
            &input,
            Path::new("/nonexistent"),
            PackageEnvironmentOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("PACKAGE_WINDOWS_COMPRESSION_LEVEL"));
    }

    #[test]
    fn zip_compression_rejects_wrong_platform() {
        let input = env(&[("PACKAGE_MACOS_ZIP_COMPRESSION_LEVEL", "3")]);
        let error = load_desktop_package_environment(
            PackagePlatform::Win32,
            &input,
            Path::new("/nonexistent"),
            PackageEnvironmentOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("requires macOS"));
    }

    #[test]
    fn ambient_detection_matches_oracle_pattern() {
        assert!(is_ambient_release_setting("DSH_DESKTOP_WINDOWS_CER_FILE"));
        assert!(is_ambient_release_setting("win_csc_link"));
        assert!(is_ambient_release_setting("DOWNLOAD_TEST_ORIGIN"));
        assert!(is_ambient_release_setting("APPLE_KEYCHAIN"));
        assert!(!is_ambient_release_setting("PATH"));
        assert!(!is_ambient_release_setting("DSH_DESKTOP_UNSIGNED"));
    }
}
