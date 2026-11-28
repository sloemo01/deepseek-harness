//! Read `pnpm view` answers about a package's published versions.

use semver::Version;
use serde_json::{Map, Value};

/// The fields a version listing prints for the package.
pub const VERSION_LIST_FIELDS: [&str; 3] = ["versions", "time", "dist-tags"];
/// The fields read for one version.
pub const VERSION_FIELDS: [&str; 6] = [
    "name",
    "version",
    "engines",
    "peerDependencies",
    "deprecated",
    "dsh",
];

/// One published version newer than the installed one, before its own manifest is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedVersion {
    pub version: String,
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub prerelease: bool,
}

/// What one version's manifest says about replacing an installed bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct VersionFacts {
    pub manifest: Value,
    pub bundle: bool,
    pub deprecated: Option<String>,
}

fn record_of(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

/// The published versions newer than the installed one, newest first.
///
/// Invalid published entries are ignored. An invalid installed version is a
/// semantic-version error, matching `semver.gt`'s loud failure.
pub fn newer_versions(answer: &Value, installed: &str) -> Result<Vec<PublishedVersion>, String> {
    let installed_version = Version::parse(installed)
        .map_err(|error| format!("Invalid Version: {installed}: {error}"))?;
    let fields = record_of(answer);
    let versions_value = fields.and_then(|fields| fields.get("versions"));
    let listed: Vec<&str> = match versions_value {
        Some(Value::String(version)) => vec![version.as_str()],
        Some(Value::Array(versions)) => versions.iter().filter_map(Value::as_str).collect(),
        _ => return Err("pnpm view answered no versions".into()),
    };
    if listed.is_empty() {
        return Err("pnpm view answered no versions".into());
    }
    let empty = Map::new();
    let time = fields
        .and_then(|fields| fields.get("time"))
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let tags = fields
        .and_then(|fields| fields.get("dist-tags"))
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut versions: Vec<Version> = listed
        .into_iter()
        .filter_map(|version| Version::parse(version).ok())
        .filter(|version| version > &installed_version)
        .collect();
    versions.sort_by(|a, b| b.cmp(a));
    Ok(versions
        .into_iter()
        .map(|version| {
            let text = version.to_string();
            PublishedVersion {
                published_at: time.get(&text).and_then(Value::as_str).map(str::to_owned),
                tags: tags
                    .iter()
                    .filter(|(_, tagged)| tagged.as_str() == Some(text.as_str()))
                    .map(|(tag, _)| tag.clone())
                    .collect(),
                prerelease: !version.pre.is_empty(),
                version: text,
            }
        })
        .collect())
}

/// What one exact version's manifest says from `pnpm view`.
pub fn version_facts(answer: &Value, name: &str, version: &str) -> VersionFacts {
    let empty = Map::new();
    let fields = answer.as_object().unwrap_or(&empty);
    let mut manifest = Map::new();
    manifest.insert(
        "name".into(),
        fields
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(name)
            .into(),
    );
    manifest.insert(
        "version".into(),
        fields
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or(version)
            .into(),
    );
    if fields.contains_key("engines") {
        manifest.insert(
            "engines".into(),
            fields.get("engines").cloned().unwrap_or(Value::Null),
        );
    }
    if fields.contains_key("peerDependencies") {
        manifest.insert(
            "peerDependencies".into(),
            fields
                .get("peerDependencies")
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    VersionFacts {
        manifest: Value::Object(manifest),
        bundle: fields
            .get("dsh")
            .and_then(Value::as_object)
            .and_then(|dsh| dsh.get("bundle"))
            .is_some_and(Value::is_object),
        deprecated: fields
            .get("deprecated")
            .and_then(Value::as_str)
            .filter(|deprecated| !deprecated.is_empty())
            .map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn newer_versions_sorts_and_annotates() {
        let answer = json!({"versions":["1.0.0","1.2.0","1.2.1-alpha","bad"],"time":{"1.2.0":"t"},"dist-tags":{"latest":"1.2.0","next":"1.2.1-alpha"}});
        let versions = newer_versions(&answer, "1.0.0").unwrap();
        assert_eq!(versions[0].version, "1.2.1-alpha");
        assert!(versions[0].prerelease);
        assert_eq!(versions[1].tags, ["latest"]);
        assert_eq!(versions[1].published_at.as_deref(), Some("t"));
    }

    #[test]
    fn invalid_installed_version_is_loud() {
        assert!(newer_versions(&json!({"versions":["1.0.0"]}), "dev").is_err());
    }

    #[test]
    fn version_facts_defaults_identity() {
        let facts = version_facts(
            &serde_json::json!({"dsh":{"bundle":{"patch":"x"}},"deprecated":"no"}),
            "n",
            "1",
        );
        assert!(facts.bundle);
        assert_eq!(facts.manifest["name"], "n");
        assert_eq!(facts.deprecated.as_deref(), Some("no"));
        assert!(!version_facts(&json!({"dsh":{"bundle":null}}), "n", "1").bundle);
    }
}
