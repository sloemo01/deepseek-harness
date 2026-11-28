//! Immutable version identity shared by one native shell and its bundled runtime.

use dsh_host::control::DESKTOP_HOST_PROTOCOL_VERSION;
use dsh_prelude::serde::{Deserialize, Serialize};
use semver::Version;

/// Release facts embedded in the bundled runtime descriptor.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopRelease {
    pub schema_version: u8,
    pub version: String,
    pub host_protocol_version: u32,
    pub node_version: String,
    pub pnpm_version: String,
}

fn valid_semver_without_metadata(value: &str) -> bool {
    Version::parse(value).is_ok()
}

/// Validate release data read from an installed or packaged filesystem resource.
pub fn parse_desktop_release(
    value: &dsh_prelude::serde_json::Value,
) -> Result<DesktopRelease, String> {
    let invalid = || "dsh desktop: invalid desktop release metadata".to_string();
    let object = value.as_object().ok_or_else(invalid)?;
    let version = object
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(invalid)?;
    let node = object
        .get("nodeVersion")
        .and_then(|v| v.as_str())
        .ok_or_else(invalid)?;
    let pnpm = object
        .get("pnpmVersion")
        .and_then(|v| v.as_str())
        .ok_or_else(invalid)?;
    if object.get("schemaVersion").and_then(|v| v.as_u64()) != Some(1)
        || !valid_semver_without_metadata(version)
        || object.get("hostProtocolVersion").and_then(|v| v.as_u64())
            != Some(DESKTOP_HOST_PROTOCOL_VERSION as u64)
        || !valid_semver_without_metadata(node)
        || !valid_semver_without_metadata(pnpm)
    {
        return Err(invalid());
    }
    Ok(DesktopRelease {
        schema_version: 1,
        version: version.to_string(),
        host_protocol_version: DESKTOP_HOST_PROTOCOL_VERSION,
        node_version: node.to_string(),
        pnpm_version: pnpm.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn validates_exact_release_metadata() {
        let release = parse_desktop_release(&json!({
            "schemaVersion":1,"version":"0.1.6","hostProtocolVersion":DESKTOP_HOST_PROTOCOL_VERSION,
            "nodeVersion":"24.0.0","pnpmVersion":"10.0.0"
        }))
        .unwrap();
        assert_eq!(release.version, "0.1.6");
        assert!(parse_desktop_release(&json!({"schemaVersion":1,"version":"0.1.6+build","hostProtocolVersion":DESKTOP_HOST_PROTOCOL_VERSION,"nodeVersion":"24.0.0","pnpmVersion":"10.0.0"})).is_err());
    }
}
