//! Resolve public release identifiers supplied by the packaging environment.

use std::collections::HashMap;

use regex::Regex;
use url::Url;

pub const DESKTOP_APP_ID_ENV: &str = "DSH_DESKTOP_APP_ID";
pub const MACOS_SIGNING_IDENTITY_ENV: &str = "DSH_DESKTOP_MACOS_SIGNING_IDENTITY";
pub const MACOS_TEAM_ID_ENV: &str = "DSH_DESKTOP_MACOS_TEAM_ID";
pub const NPM_REGISTRY_ENV: &str = "DSH_DESKTOP_NPM_REGISTRY";
pub const DEFAULT_NPM_REGISTRY: &str = "https://registry.npmjs.org/";

fn require_environment_value(env: &HashMap<String, String>, name: &str) -> Result<String, String> {
    let value = env.get(name).map(|v| v.trim()).unwrap_or("");
    if value.is_empty() {
        Err(format!(
            "desktop release environment: {name} must be set to a non-empty value"
        ))
    } else {
        Ok(value.to_string())
    }
}

/// Resolve the npm registry used to materialize the bundled runtime.
pub fn resolve_npm_registry(env: &HashMap<String, String>) -> Result<String, String> {
    let configured = env.get(NPM_REGISTRY_ENV).map(|v| v.trim()).unwrap_or("");
    if configured.is_empty() {
        return Ok(DEFAULT_NPM_REGISTRY.into());
    }
    let url = Url::parse(configured).map_err(|_| {
        format!("desktop release environment: {NPM_REGISTRY_ENV} must be an HTTPS origin")
    })?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "/" | "")
    {
        return Err(format!(
            "desktop release environment: {NPM_REGISTRY_ENV} must be an HTTPS origin without credentials, path, query, or fragment"
        ));
    }
    Ok(url.origin().ascii_serialization())
}

/// Resolve and validate the reverse-DNS application identifier.
pub fn resolve_desktop_app_id(env: &HashMap<String, String>) -> Result<String, String> {
    let app_id = require_environment_value(env, DESKTOP_APP_ID_ENV)?;
    let valid = Regex::new(r"^[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+$")
        .unwrap()
        .is_match(&app_id);
    if !valid {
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

pub fn resolve_macos_signing_environment(
    env: &HashMap<String, String>,
) -> Result<MacOSSigningEnvironment, String> {
    let signing_identity = require_environment_value(env, MACOS_SIGNING_IDENTITY_ENV)?;
    if signing_identity.starts_with("Developer ID Application:") {
        return Err(format!(
            "desktop release environment: {MACOS_SIGNING_IDENTITY_ENV} must omit the \"Developer ID Application:\" prefix"
        ));
    }
    let team_id = require_environment_value(env, MACOS_TEAM_ID_ENV)?;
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

/// Resolve one complete credential set accepted by Apple's notary service.
pub fn resolve_macos_notarization_environment(
    env: &HashMap<String, String>,
) -> Result<MacOSNotarizationEnvironment, String> {
    let present = |name| env.get(name).is_some();
    if present("APPLE_ID") || present("APPLE_APP_SPECIFIC_PASSWORD") || present("APPLE_TEAM_ID") {
        return Ok(MacOSNotarizationEnvironment::AppleId {
            apple_id: require_environment_value(env, "APPLE_ID")?,
            apple_id_password: require_environment_value(env, "APPLE_APP_SPECIFIC_PASSWORD")?,
            team_id: require_environment_value(env, "APPLE_TEAM_ID")?,
        });
    }
    if present("APPLE_API_KEY") || present("APPLE_API_KEY_ID") || present("APPLE_API_ISSUER") {
        return Ok(MacOSNotarizationEnvironment::ApiKey {
            apple_api_key: require_environment_value(env, "APPLE_API_KEY")?,
            apple_api_key_id: require_environment_value(env, "APPLE_API_KEY_ID")?,
            apple_api_issuer: require_environment_value(env, "APPLE_API_ISSUER")?,
        });
    }
    let profile = env
        .get("APPLE_KEYCHAIN_PROFILE")
        .map(|v| v.trim())
        .unwrap_or("");
    if !profile.is_empty() {
        let keychain = env
            .get("APPLE_KEYCHAIN")
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        return Ok(MacOSNotarizationEnvironment::KeychainProfile {
            keychain_profile: profile.into(),
            keychain,
        });
    }
    Err("desktop release environment: macOS packaging requires APPLE_API_KEY, APPLE_API_KEY_ID, and APPLE_API_ISSUER; APPLE_ID, APPLE_APP_SPECIFIC_PASSWORD, and APPLE_TEAM_ID; or APPLE_KEYCHAIN_PROFILE".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_registry_appid_and_notarization_sets() {
        let env = HashMap::new();
        assert_eq!(resolve_npm_registry(&env).unwrap(), DEFAULT_NPM_REGISTRY);
        assert!(resolve_desktop_app_id(&env).is_err());
        let env = HashMap::from([
            (NPM_REGISTRY_ENV.into(), "https://mirror.example/".into()),
            (DESKTOP_APP_ID_ENV.into(), "com.example.deepseek".into()),
        ]);
        assert_eq!(
            resolve_npm_registry(&env).unwrap(),
            "https://mirror.example"
        );
        assert_eq!(
            resolve_desktop_app_id(&env).unwrap(),
            "com.example.deepseek"
        );
    }
}
