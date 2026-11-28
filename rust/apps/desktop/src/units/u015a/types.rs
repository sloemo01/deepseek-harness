//! Shared constants and descriptors used across the packaging script ports. These mirror
//! `apps/desktop/src/release.ts`, `runtime-tree.ts`, and `core-package-set.ts`, which are
//! owned by other migration units; the minimal shapes needed by this unit's behavior are
//! reproduced here so the unit stays self-contained.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const DESKTOP_PACKAGE_SET_FILE: &str = "desktop-packages.json";
pub const DESKTOP_PACKAGES_DIR: &str = "desktop-packages";
pub const DESKTOP_HOST_PACKAGE: &str = "@deepseek-ai/dsh-desktop-host";
pub const DSH_PACKAGE: &str = "@deepseek-ai/dsh";
pub const DESKTOP_HOST_RUNTIME_FILES: [&str; 2] = ["lib/index.js", "lib/cli.js"];
pub const DESKTOP_RUNTIME_FILE: &str = "desktop-runtime.json";

/// Immutable version identity shared by one shell and its bundled dsh runtime.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopRelease {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub version: String,
    #[serde(rename = "hostProtocolVersion")]
    pub host_protocol_version: u32,
    #[serde(rename = "nodeVersion")]
    pub node_version: String,
    #[serde(rename = "pnpmVersion")]
    pub pnpm_version: String,
}

/// Build target whose prepared payload the disposable project or installer runs against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopTargetPlatform {
    pub platform: &'static str,
    pub arch: &'static str,
}

/// Return the platform and architecture of the payload one release target prepares.
pub fn desktop_target_platform(target: &str) -> Result<DesktopTargetPlatform, String> {
    match target {
        "mac-arm64" => Ok(DesktopTargetPlatform {
            platform: "darwin",
            arch: "arm64",
        }),
        "mac-x64" => Ok(DesktopTargetPlatform {
            platform: "darwin",
            arch: "x64",
        }),
        "win-x64" => Ok(DesktopTargetPlatform {
            platform: "win32",
            arch: "x64",
        }),
        other => Err(format!("desktop build: unsupported target {other}")),
    }
}

/// One immutable npm tarball in the Desktop core package set.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopCorePackageRecord {
    pub name: String,
    pub version: String,
    pub file: String,
    pub bytes: u64,
    pub integrity: String,
}

/// Complete union of the first-party package closures rooted at dsh and its private Host.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopCorePackageSet {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub packages: Vec<DesktopCorePackageRecord>,
}

fn valid_package_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let valid_part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    let valid_chars = |part: &str| {
        part.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '~' | '-')
        })
    };
    if let Some(scoped) = name.strip_prefix('@') {
        let mut parts = scoped.splitn(2, '/');
        let (Some(scope), Some(package)) = (parts.next(), parts.next()) else {
            return false;
        };
        return valid_part(scope)
            && valid_chars(scope)
            && valid_part(package)
            && valid_chars(package);
    }
    valid_part(name) && valid_chars(name)
}

fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.chars().next().unwrap().is_ascii_alphanumeric()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '_' | '-'))
}

fn valid_file_name(file: &str) -> bool {
    file.ends_with(".tgz")
        && file.len() > 4
        && file.chars().next().unwrap().is_ascii_alphanumeric()
        && file[..file.len() - 4]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn valid_integrity(integrity: &str) -> bool {
    let Some(digest) = integrity.strip_prefix("sha512-") else {
        return false;
    };
    let trailing_equals = digest.chars().rev().take_while(|c| *c == '=').count();
    if trailing_equals > 2 {
        return false;
    }
    let body = &digest[..digest.len() - trailing_equals];
    !body.is_empty()
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
}

/// Validate package-set data read from a release artifact or active profile, mirroring
/// `parseDesktopCorePackageSet` in the oracle's core-package-set module.
pub fn parse_desktop_core_package_set(
    value: &serde_json::Value,
    expected_release_version: Option<&str>,
) -> Result<DesktopCorePackageSet, String> {
    use serde_json::Value;
    let object = value
        .as_object()
        .ok_or("desktop package set: invalid descriptor")?;
    if object.get("schemaVersion") != Some(&Value::from(1)) {
        return Err("desktop package set: invalid descriptor".to_string());
    }
    let packages = object
        .get("packages")
        .and_then(Value::as_array)
        .ok_or("desktop package set: invalid descriptor")?;
    let mut records = Vec::new();
    for entry in packages {
        let record = entry
            .as_object()
            .ok_or("desktop package set: invalid package record")?;
        let get_str = |key: &str| record.get(key).and_then(Value::as_str);
        let (name, version, file, integrity) = match (
            get_str("name"),
            get_str("version"),
            get_str("file"),
            get_str("integrity"),
        ) {
            (Some(n), Some(v), Some(f), Some(i)) => (n, v, f, i),
            _ => return Err("desktop package set: invalid package record".to_string()),
        };
        let bytes = record
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or("desktop package set: invalid package record")?;
        if !valid_package_name(name)
            || !valid_version(version)
            || !valid_file_name(file)
            || !valid_integrity(integrity)
        {
            return Err("desktop package set: invalid package record".to_string());
        }
        if let Some(expected) = expected_release_version {
            if (name == DSH_PACKAGE || name == DESKTOP_HOST_PACKAGE) && version != expected {
                return Err(format!(
                    "desktop package set: {name} must be version {expected}"
                ));
            }
        }
        records.push(DesktopCorePackageRecord {
            name: name.to_string(),
            version: version.to_string(),
            file: file.to_string(),
            bytes,
            integrity: integrity.to_string(),
        });
    }
    for required in [DSH_PACKAGE, DESKTOP_HOST_PACKAGE] {
        if !records.iter().any(|record| record.name == required) {
            return Err(format!("desktop package set: missing {required}"));
        }
    }
    records.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(DesktopCorePackageSet {
        schema_version: 1,
        packages: records,
    })
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_platforms_match_oracle() {
        assert_eq!(
            desktop_target_platform("win-x64").unwrap().platform,
            "win32"
        );
        assert_eq!(desktop_target_platform("mac-arm64").unwrap().arch, "arm64");
        assert!(desktop_target_platform("linux-x64").is_err());
    }

    #[test]
    fn package_set_validation_accepts_wellformed() {
        let value = serde_json::json!({
            "schemaVersion": 1,
            "packages": [
                { "name": "@deepseek-ai/dsh", "version": "1.0.0", "file": "dsh-1.0.0.tgz", "bytes": 10, "integrity": "sha512-AAAA" },
                { "name": "@deepseek-ai/dsh-desktop-host", "version": "1.0.0", "file": "host-1.0.0.tgz", "bytes": 10, "integrity": "sha512-BBBB" },
            ],
        });
        let set = parse_desktop_core_package_set(&value, Some("1.0.0")).unwrap();
        assert_eq!(set.packages.len(), 2);
    }

    #[test]
    fn package_set_validation_rejects_missing_host() {
        let value = serde_json::json!({
            "schemaVersion": 1,
            "packages": [
                { "name": "@deepseek-ai/dsh", "version": "1.0.0", "file": "dsh-1.0.0.tgz", "bytes": 10, "integrity": "sha512-AAAA" },
            ],
        });
        assert!(parse_desktop_core_package_set(&value, None).is_err());
    }
}
