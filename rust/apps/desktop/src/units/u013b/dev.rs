//! Development-launcher validation and environment construction.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use dsh_prelude::serde_json::Value;

/// Read a package manifest version with the oracle's exact failure wording.
pub fn package_version(path: &Path, subject: &str) -> Result<String, String> {
    let raw = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let manifest: Value =
        dsh_prelude::serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    manifest
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("desktop development: {subject} has no version"))
}

/// Validate an inspector/debug port environment override.
pub fn debug_port(
    environment: &HashMap<String, String>,
    name: &str,
    fallback: u16,
) -> Result<u16, String> {
    let value = environment.get(name).map(String::as_str).unwrap_or("");
    if value.is_empty() {
        return Ok(fallback);
    }
    match value.parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(format!(
            "desktop development: {name} must be an integer from 1 through 65535"
        )),
    }
}

/// Environment additions used by the native development launcher.
pub fn development_launch_environment(
    environment: &HashMap<String, String>,
    home: &str,
    primary_runtime_dir: &str,
    host_port: u16,
) -> HashMap<String, String> {
    let mut result = environment.clone();
    result.insert("DSH_HOME".into(), home.into());
    result.insert(
        "DSH_DESKTOP_PRIMARY_RUNTIME_DIR".into(),
        environment
            .get("DSH_DESKTOP_PRIMARY_RUNTIME_DIR")
            .cloned()
            .unwrap_or_else(|| primary_runtime_dir.into()),
    );
    result.insert(
        "DSH_DESKTOP_HOST_INSPECT_PORT".into(),
        host_port.to_string(),
    );
    result.insert(
        "DSH_DESKTOP_OPEN_DEVTOOLS".into(),
        environment
            .get("DSH_DESKTOP_OPEN_DEVTOOLS")
            .cloned()
            .unwrap_or_else(|| "1".into()),
    );
    result.insert(
        "ELECTRON_ENABLE_LOGGING".into(),
        environment
            .get("ELECTRON_ENABLE_LOGGING")
            .cloned()
            .unwrap_or_else(|| "1".into()),
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_port_validation() {
        let env = HashMap::from([("PORT".to_string(), "9229".to_string())]);
        assert_eq!(debug_port(&env, "PORT", 1).unwrap(), 9229);
        assert!(debug_port(&env, "MISSING", 1).is_ok());
        let bad = HashMap::from([("PORT".to_string(), "0".to_string())]);
        assert!(debug_port(&bad, "PORT", 1).is_err());
    }
}
