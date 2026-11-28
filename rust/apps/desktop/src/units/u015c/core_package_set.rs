//! Signed local npm package set that supplies the Desktop-owned dsh runtime and private Host.
//!
//! This is a dependency-free port of `apps/desktop/src/core-package-set.ts`; error strings are
//! part of the release tooling contract and are therefore preserved verbatim.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use dsh_prelude::serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};

pub const DESKTOP_PACKAGE_SET_FILE: &str = "desktop-packages.json";
pub const DESKTOP_PACKAGES_DIR: &str = "desktop-packages";
pub const DESKTOP_HOST_PACKAGE: &str = "@deepseek-ai/dsh-desktop-host";
pub const DESKTOP_HOST_RUNTIME_FILES: [&str; 2] = ["lib/index.js", "lib/cli.js"];
pub const DSH_PACKAGE: &str = "@deepseek-ai/dsh";
const RELEASE_PACKAGES: [&str; 2] = [DSH_PACKAGE, DESKTOP_HOST_PACKAGE];
const MAX_SAFE_INTEGER: u64 = (1u64 << 53) - 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopCorePackageRecord {
    pub name: String,
    pub version: String,
    pub file: String,
    pub bytes: u64,
    pub integrity: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopCorePackageSet {
    pub schema_version: u8,
    pub packages: Vec<DesktopCorePackageRecord>,
}

fn valid_package_name(value: &str) -> bool {
    fn component(value: &str) -> bool {
        let mut chars = value.chars();
        matches!(chars.next(), Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit())
            && chars.all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '~' | '-')
            })
    }
    if let Some(rest) = value.strip_prefix('@') {
        let Some((scope, name)) = rest.split_once('/') else {
            return false;
        };
        !scope.is_empty() && !name.is_empty() && component(scope) && component(name)
    } else {
        !value.is_empty() && component(value)
    }
}

fn valid_version(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '_' | '-'))
}

fn valid_file(value: &str) -> bool {
    value.ends_with(".tgz")
        && value.len() > ".tgz".len()
        && matches!(value.chars().next(), Some(first) if first.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn valid_integrity(value: &str) -> bool {
    let Some(encoded) = value.strip_prefix("sha512-") else {
        return false;
    };
    let body = encoded.trim_end_matches('=');
    !body.is_empty()
        && encoded.len() - body.len() <= 2
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
}

fn record_error<T>() -> Result<T, String> {
    Err("desktop package set: invalid package record".to_string())
}

/// Validate package-set data read from a release artifact or active profile.
///
/// The input is JSON-like data, not a structurally trusted Rust type, because malformed field
/// types must receive the exact descriptor/record errors rather than serde's diagnostics.
pub fn parse_desktop_core_package_set(
    value: &dsh_prelude::serde_json::Value,
    expected_release_version: Option<&str>,
) -> Result<DesktopCorePackageSet, String> {
    use dsh_prelude::serde_json::Value;
    let Some(object) = value.as_object() else {
        return Err("desktop package set: invalid descriptor".to_string());
    };
    if object.get("schemaVersion") != Some(&Value::from(1)) {
        return Err("desktop package set: invalid descriptor".to_string());
    }
    let Some(entries) = object.get("packages").and_then(Value::as_array) else {
        return Err("desktop package set: invalid descriptor".to_string());
    };
    let mut packages = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            return record_error()?;
        };
        let name = entry.get("name").and_then(Value::as_str);
        let version = entry.get("version").and_then(Value::as_str);
        let file = entry.get("file").and_then(Value::as_str);
        let bytes = entry.get("bytes").and_then(Value::as_u64);
        let integrity = entry.get("integrity").and_then(Value::as_str);
        let (Some(name), Some(version), Some(file), Some(bytes), Some(integrity)) =
            (name, version, file, bytes, integrity)
        else {
            return record_error()?;
        };
        if !valid_package_name(name)
            || !valid_version(version)
            || !valid_file(file)
            || bytes > MAX_SAFE_INTEGER
            || !valid_integrity(integrity)
        {
            return record_error()?;
        }
        packages.push(DesktopCorePackageRecord {
            name: name.to_string(),
            version: version.to_string(),
            file: file.to_string(),
            bytes,
            integrity: integrity.to_string(),
        });
    }
    let names: HashSet<_> = packages.iter().map(|entry| entry.name.as_str()).collect();
    let files: HashSet<_> = packages.iter().map(|entry| entry.file.as_str()).collect();
    if names.len() != packages.len() || files.len() != packages.len() {
        return Err("desktop package set: duplicate package name or filename".to_string());
    }
    let mut sorted = packages.clone();
    sorted.sort_by(|left, right| left.name.cmp(&right.name));
    if sorted != packages {
        return Err("desktop package set: packages must be sorted by name".to_string());
    }
    for release_name in RELEASE_PACKAGES {
        let Some(entry) = packages
            .iter()
            .find(|candidate| candidate.name == release_name)
        else {
            return Err(format!("desktop package set: missing {release_name}"));
        };
        if let Some(expected) = expected_release_version {
            if entry.version != expected {
                return Err(format!(
                    "desktop package set: {release_name}@{} does not match Desktop {expected}",
                    entry.version
                ));
            }
        }
    }
    Ok(DesktopCorePackageSet {
        schema_version: 1,
        packages,
    })
}

/// Read and structurally validate one profile's core package descriptor.
pub fn read_desktop_core_package_set(
    project_dir: impl AsRef<Path>,
    expected_release_version: Option<&str>,
) -> Result<DesktopCorePackageSet, String> {
    let path = project_dir.as_ref().join(DESKTOP_PACKAGE_SET_FILE);
    let value = (|| {
        let raw = fs::read_to_string(&path)?;
        dsh_prelude::serde_json::from_str::<dsh_prelude::serde_json::Value>(&raw)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    })();
    let value = match value {
        Ok(value) => value,
        Err(error) => {
            return Err(format!(
                "desktop package set: failed to read {}: {error}",
                path.display()
            ));
        }
    };
    parse_desktop_core_package_set(&value, expected_release_version)
}

pub fn desktop_core_package_spec(record: &DesktopCorePackageRecord) -> String {
    format!("file:./{DESKTOP_PACKAGES_DIR}/{}", record.file)
}

/// The exact pnpm override map that keeps every core package off registries.
pub fn desktop_core_package_overrides(
    package_set: &DesktopCorePackageSet,
) -> BTreeMap<String, String> {
    package_set
        .packages
        .iter()
        .map(|record| (record.name.clone(), desktop_core_package_spec(record)))
        .collect()
}

pub fn desktop_dsh_package_spec(package_set: &DesktopCorePackageSet) -> Result<String, String> {
    let Some(record) = package_set
        .packages
        .iter()
        .find(|entry| entry.name == DSH_PACKAGE)
    else {
        return Err(format!("desktop package set: missing {DSH_PACKAGE}"));
    };
    Ok(desktop_core_package_spec(record))
}

fn sha512_integrity(body: &[u8]) -> String {
    let digest = Sha512::digest(body);
    format!("sha512-{}", BASE64.encode(digest))
}

/// Verify every local tarball and reject extra package files before pnpm executes them.
pub fn verify_desktop_core_package_set(
    project_dir: impl AsRef<Path>,
    expected_release_version: &str,
) -> Result<DesktopCorePackageSet, String> {
    let project_dir = project_dir.as_ref();
    let package_set = read_desktop_core_package_set(project_dir, Some(expected_release_version))?;
    let package_dir = project_dir.join(DESKTOP_PACKAGES_DIR);
    let mut expected_files: Vec<_> = package_set
        .packages
        .iter()
        .map(|entry| entry.file.clone())
        .collect();
    expected_files.sort();
    let actual_files = match fs::read_dir(&package_dir) {
        Ok(entries) => {
            let mut names = Vec::new();
            for entry in entries {
                match entry {
                    Ok(entry) => names.push(entry.file_name().to_string_lossy().into_owned()),
                    Err(error) => {
                        return Err(format!(
                            "desktop package set: failed to read {}: {error}",
                            package_dir.display()
                        ));
                    }
                }
            }
            names.sort();
            names
        }
        Err(error) => {
            return Err(format!(
                "desktop package set: failed to read {}: {error}",
                package_dir.display()
            ));
        }
    };
    if actual_files != expected_files {
        return Err(
            "desktop package set: package directory does not match its descriptor".to_string(),
        );
    }
    for record in &package_set.packages {
        let path = package_dir.join(&record.file);
        let Ok(metadata) = fs::metadata(&path) else {
            return Err(format!(
                "desktop package set: {} is not a regular file",
                record.file
            ));
        };
        if !metadata.is_file() {
            return Err(format!(
                "desktop package set: {} is not a regular file",
                record.file
            ));
        }
        let body = fs::read(&path).map_err(|error| {
            format!(
                "desktop package set: failed to read {}: {error}",
                path.display()
            )
        })?;
        if body.len() as u64 != record.bytes || sha512_integrity(&body) != record.integrity {
            return Err(format!(
                "desktop package set: integrity check failed for {}",
                record.file
            ));
        }
    }
    Ok(package_set)
}

fn escape_reg_exp(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(
            c,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

fn registry_resolution_line(line: &str, name: &str, version: &str) -> bool {
    let Some(rest) = line.strip_prefix("  ") else {
        return false;
    };
    let rest = rest.strip_prefix(['\'', '"']).unwrap_or(rest);
    // The source escapes both user-controlled parts before building a regular expression,
    // so an exact literal matcher is equivalent and avoids making lockfile text a regex input.
    let _ = escape_reg_exp;
    let needle = format!("{name}@{version}");
    let Some(after) = rest.strip_prefix(&needle) else {
        return false;
    };
    let after = if let Some(parenthesized) = after.strip_prefix('(') {
        let Some(end) = parenthesized.find(')') else {
            return false;
        };
        &parenthesized[end + 1..]
    } else {
        after
    };
    let after = after.strip_prefix(['\'', '"']).unwrap_or(after);
    after.starts_with(':')
}

/// Reject a lockfile that resolved any packaged core name through a registry version.
pub fn verify_desktop_core_lockfile(
    lockfile: &str,
    package_set: &DesktopCorePackageSet,
) -> Result<(), String> {
    for record in &package_set.packages {
        if lockfile
            .lines()
            .any(|line| registry_resolution_line(line, &record.name, &record.version))
        {
            return Err(format!(
                "desktop package set: lockfile resolved {}@{} outside the local package set",
                record.name, record.version
            ));
        }
    }
    Ok(())
}

pub fn desktop_core_package_set_path(project_dir: impl AsRef<Path>) -> PathBuf {
    project_dir.as_ref().join(DESKTOP_PACKAGE_SET_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn record(name: &str, version: &str, file: &str) -> DesktopCorePackageRecord {
        DesktopCorePackageRecord {
            name: name.to_string(),
            version: version.to_string(),
            file: file.to_string(),
            bytes: 0,
            integrity: format!("sha512-{}", BASE64.encode(Sha512::digest([]))),
        }
    }

    #[test]
    fn validates_sorted_release_packages() {
        let host = record(DESKTOP_HOST_PACKAGE, "1.2.3", "a-host.tgz");
        let dsh = record(DSH_PACKAGE, "1.2.3", "a-dsh.tgz");
        let value = json!({"schemaVersion":1,"packages":[dsh,host]});
        let parsed = parse_desktop_core_package_set(&value, Some("1.2.3")).unwrap();
        assert_eq!(parsed.packages.len(), 2);
        assert_eq!(
            desktop_dsh_package_spec(&parsed).unwrap(),
            "file:./desktop-packages/a-dsh.tgz"
        );
    }

    #[test]
    fn rejects_unsorted_and_missing_entries_with_oracle_text() {
        let host = record(DESKTOP_HOST_PACKAGE, "1", "z.tgz");
        let dsh = record(DSH_PACKAGE, "1", "a.tgz");
        let value = json!({"schemaVersion":1,"packages":[host,dsh]});
        assert_eq!(
            parse_desktop_core_package_set(&value, None).unwrap_err(),
            "desktop package set: packages must be sorted by name"
        );
    }

    #[test]
    fn detects_registry_lockfile_resolution_only_for_exact_records() {
        let mut host = record(DESKTOP_HOST_PACKAGE, "1.0.0", "host.tgz");
        host.name = "@deepseek-ai/dsh-desktop-host".into();
        let mut dsh = record(DSH_PACKAGE, "1.0.0", "dsh.tgz");
        dsh.name = DSH_PACKAGE.into();
        let set = DesktopCorePackageSet {
            schema_version: 1,
            packages: vec![host, dsh],
        };
        assert!(verify_desktop_core_lockfile("  '@deepseek-ai/dsh@1.0.0':", &set).is_err());
        assert!(verify_desktop_core_lockfile("  '@deepseek-ai/dsh@1.0.1':", &set).is_ok());
        assert!(verify_desktop_core_lockfile("      '@deepseek-ai/dsh@1.0.0':", &set).is_ok());
    }
}
