//! Plugin/runtime compatibility evaluation and profile-local exemptions.

use regex::Regex;
use semver::{Version, VersionReq};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Independent profile metadata; neither package manifests nor Cordis patches carry grants.
pub const PROFILE_COMPATIBILITY_FILENAME: &str = "compatibility.json";

fn package_name_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*$").unwrap())
}

/// Unmet dsh requirements and the exact plugin/runtime exemption decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCompatibility {
    pub name: String,
    pub version: String,
    pub runtime_version: String,
    /// Only requirements the running dsh version does not satisfy.
    pub requirements: BTreeMap<String, String>,
    pub exempted: bool,
}

fn object_of<'a>(value: &'a Value, field: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{field} must be an object"))
}

fn runtime_version_of(value: &str) -> Result<(), String> {
    if Version::parse(value).is_err() {
        return Err(format!(
            "Invalid dsh runtime version: {}; expected a semantic version",
            serde_json::to_string(value).unwrap_or_default()
        ));
    }
    Ok(())
}

fn identity_field(manifest: &Map<String, Value>, field: &str) -> Result<String, String> {
    match manifest.get(field).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_owned()),
        _ => Err(format!(
            "Plugin manifest {field} must be a non-empty string when dsh requirements are unmet"
        )),
    }
}

fn satisfies(runtime_version: &str, range: &str) -> bool {
    if range.trim().is_empty() {
        return false;
    }
    let Ok(version) = Version::parse(runtime_version) else {
        return false;
    };
    let Ok(requirement) = VersionReq::parse(range) else {
        return false;
    };
    requirement.matches(&version)
}

fn unmet_requirements(
    fields: &Map<String, Value>,
    runtime_version: &str,
) -> Result<BTreeMap<String, String>, String> {
    if let Some(engines_value) = fields.get("engines") {
        let engines = object_of(engines_value, "Plugin manifest engines")?;
        if let Some(range_value) = engines.get("dsh") {
            let Some(range) = range_value.as_str() else {
                return Err("Plugin manifest engines.dsh must be a string".into());
            };
            return Ok(if satisfies(runtime_version, range) {
                BTreeMap::new()
            } else {
                [("engines.dsh".to_owned(), range.to_owned())]
                    .into_iter()
                    .collect()
            });
        }
    }
    let Some(peer_value) = fields.get("peerDependencies") else {
        return Ok(BTreeMap::new());
    };
    let dependencies = object_of(peer_value, "Plugin manifest peerDependencies")?;
    let mut unmet = BTreeMap::new();
    for (name, range_value) in dependencies {
        let Some(range) = range_value.as_str() else {
            return Err(format!(
                "Plugin manifest peerDependencies[{}] must be a string",
                serde_json::to_string(name).unwrap_or_default()
            ));
        };
        if name != "@deepseek-ai/dsh" && !name.starts_with("@deepseek-ai/dsh-") {
            continue;
        }
        let requirement = if matches!(range, "workspace:^" | "workspace:~" | "workspace:*") {
            runtime_version
        } else {
            range
        };
        if !satisfies(runtime_version, requirement) {
            unmet.insert(name.clone(), range.to_owned());
        }
    }
    Ok(unmet)
}

/// Check plugin dsh requirements against the runtime. An own `engines.dsh`
/// range decides alone; otherwise every `@deepseek-ai/dsh*` peer must match.
pub fn evaluate_plugin_compatibility(
    manifest: &Value,
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> Result<Option<PluginCompatibility>, String> {
    runtime_version_of(runtime_version)?;
    let fields = object_of(manifest, "Plugin manifest")?;
    let requirements = unmet_requirements(fields, runtime_version)?;
    if requirements.is_empty() {
        return Ok(None);
    }
    let name = identity_field(fields, "name")?;
    let version = identity_field(fields, "version")?;
    let key = format!("{name}@{version}");
    let exempted = exemptions
        .get(&key)
        .is_some_and(|versions| versions.iter().any(|v| v == runtime_version));
    Ok(Some(PluginCompatibility {
        name,
        version,
        runtime_version: runtime_version.to_owned(),
        requirements,
        exempted,
    }))
}

/// English diagnostic used by logs and stderr.
pub fn plugin_compatibility_warning(issue: &PluginCompatibility) -> String {
    let key = format!("{}@{}", issue.name, issue.version);
    format!(
        "Plugin {key} is incompatible with dsh {}: requirements {}. Running it may cause crashes or data loss. Update the plugin or install a plugin version compatible with this dsh runtime. To accept this risk explicitly, grant the exact-version exemption for {key} on dsh {} with `dsh plugin allow-version` or the plugin manager, then retry the installation or restart dsh. Exact-version exemption: {}.",
        issue.runtime_version,
        serde_json::to_string(&issue.requirements).unwrap_or_else(|_| "{}".into()),
        issue.runtime_version,
        if issue.exempted {
            "active"
        } else {
            "not active"
        }
    )
}

/// Whether an exemption names a canonical exact SemVer, including build metadata.
pub fn is_exact_plugin_version(value: &str) -> bool {
    Version::parse(value).is_ok_and(|version| version.to_string() == value)
}

/// Validate one explicit exemption without granting it.
pub fn validate_plugin_version_exemption(
    package_version: &str,
    runtime_version: &str,
) -> Result<(), String> {
    let separator = package_version.rfind('@');
    let valid = separator.is_some_and(|separator| {
        separator > 0
            && package_name_regex().is_match(&package_version[..separator])
            && is_exact_plugin_version(&package_version[separator + 1..])
            && is_exact_plugin_version(runtime_version)
    });
    if valid {
        Ok(())
    } else {
        Err("Version exemptions require an exact npm package-name@version and an exact DSH runtime version".into())
    }
}

/// What one profile's compatibility file currently authorizes, and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileCompatibility {
    pub exemptions: BTreeMap<String, Vec<String>>,
    pub warnings: Vec<String>,
    /// Whether writing would not discard rejected content.
    pub rewritable: bool,
}

fn compatibility_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join(PROFILE_COMPATIBILITY_FILENAME)
}

/// Read the profile's independent compatibility file without loading plugins.
/// Bad files authorize nothing and are reported rather than failing boot.
pub fn read_profile_compatibility(profile_dir: &Path) -> ProfileCompatibility {
    let filename = compatibility_path(profile_dir);
    let unreadable = |reason: String| ProfileCompatibility {
        exemptions: BTreeMap::new(),
        warnings: vec![format!(
            "{} {reason}; treating the profile as having no exemptions",
            filename.display()
        )],
        rewritable: false,
    };
    let text = match fs::read_to_string(&filename) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ProfileCompatibility {
                exemptions: BTreeMap::new(),
                warnings: Vec::new(),
                rewritable: true,
            };
        }
        Err(error) => return unreadable(format!("cannot be read ({error})")),
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => return unreadable(format!("is not valid JSON ({error})")),
    };
    let Some(records) = value.as_object() else {
        return unreadable("must map exact package@version keys to DSH version lists".into());
    };
    let mut exemptions = BTreeMap::new();
    let mut warnings = Vec::new();
    for (key, versions) in records {
        let separator = key.rfind('@');
        let valid_key = separator.is_some_and(|separator| {
            separator > 0
                && package_name_regex().is_match(&key[..separator])
                && is_exact_plugin_version(&key[separator + 1..])
        });
        if !valid_key {
            warnings.push(format!(
                "{}: {} is not an exact package-name@version key; the record is ignored",
                filename.display(),
                serde_json::to_string(key).unwrap_or_default()
            ));
            continue;
        }
        let valid_versions = versions.as_array().is_some_and(|versions| {
            versions
                .iter()
                .all(|version| version.as_str().is_some_and(is_exact_plugin_version))
        });
        if !valid_versions {
            warnings.push(format!(
                "{}: {key} must contain a list of exact DSH versions; the record is ignored",
                filename.display()
            ));
            continue;
        }
        exemptions.insert(
            key.clone(),
            versions
                .as_array()
                .unwrap_or(&Vec::new())
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
        );
    }
    ProfileCompatibility {
        exemptions,
        rewritable: warnings.is_empty(),
        warnings,
    }
}

pub fn read_profile_version_exemptions(profile_dir: &Path) -> BTreeMap<String, Vec<String>> {
    read_profile_compatibility(profile_dir).exemptions
}

fn write_file_atomic_0600(path: &Path, content: &str) -> std::io::Result<()> {
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temp, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temp, path)?;
    Ok(())
}

/// Persist one informed grant or revocation. The caller supplies the current
/// runtime explicitly so tests and embedders do not depend on package layout.
pub fn set_profile_version_exemption(
    profile_dir: &Path,
    package_version: &str,
    runtime_version: &str,
    enabled: bool,
    accept_risk: bool,
    current_runtime_version: &str,
) -> Result<(), String> {
    validate_plugin_version_exemption(package_version, runtime_version)?;
    if enabled && !accept_risk {
        return Err("Incompatible plugins may cause crashes or data loss. To grant this exact-version exemption, explicitly acknowledge the risk with --accept-risk (acceptRisk: true).".into());
    }
    if enabled && runtime_version != current_runtime_version {
        return Err(format!(
            "Cannot approve DSH {runtime_version}: this application runs DSH {current_runtime_version}. Use --dsh-version {current_runtime_version}."
        ));
    }
    fs::create_dir_all(profile_dir).map_err(|e| e.to_string())?;
    let filename = compatibility_path(profile_dir);
    let current = read_profile_compatibility(profile_dir);
    if !current.rewritable {
        return Err(format!(
            "{PROFILE_COMPATIBILITY_FILENAME} must be repaired before exemptions change:\n{}",
            current.warnings.join("\n")
        ));
    }
    let mut exemptions = current.exemptions;
    if enabled {
        let mut versions: BTreeSet<String> = exemptions
            .get(package_version)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        versions.insert(runtime_version.to_owned());
        exemptions.insert(package_version.to_owned(), versions.into_iter().collect());
    } else {
        let retained: Vec<String> = exemptions
            .get(package_version)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|version| version != runtime_version)
            .collect();
        if retained.is_empty() {
            exemptions.remove(package_version);
        } else {
            exemptions.insert(package_version.to_owned(), retained);
        }
    }
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&exemptions).map_err(|e| e.to_string())?
    );
    write_file_atomic_0600(&filename, &text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_versions_are_canonical() {
        assert!(is_exact_plugin_version("1.2.3"));
        assert!(is_exact_plugin_version("1.2.3-alpha.1+build.7"));
        assert!(!is_exact_plugin_version("v1.2.3"));
        assert!(!is_exact_plugin_version("1.2"));
        assert!(!is_exact_plugin_version(" 1.2.3"));
    }

    #[test]
    fn engines_dsh_decides_alone() {
        let manifest = json!({"name":"x","version":"1.0.0","engines":{"dsh":"^1.0.0"},"peerDependencies":{"@deepseek-ai/dsh":"^99.0.0"}});
        assert!(
            evaluate_plugin_compatibility(&manifest, &BTreeMap::new(), "1.2.0")
                .unwrap()
                .is_none()
        );
        let issue = evaluate_plugin_compatibility(&manifest, &BTreeMap::new(), "2.0.0")
            .unwrap()
            .unwrap();
        assert_eq!(issue.requirements["engines.dsh"], "^1.0.0");
    }

    #[test]
    fn validates_exemption_identity() {
        assert!(validate_plugin_version_exemption("@scope/x@1.2.3", "0.1.0").is_ok());
        assert!(validate_plugin_version_exemption("@scope/x@^1.2.3", "0.1.0").is_err());
        assert!(validate_plugin_version_exemption("x", "0.1.0").is_err());
    }
}
