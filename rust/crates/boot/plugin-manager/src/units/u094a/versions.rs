//! Read `pnpm view` answers about published versions.

use semver::Version;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedVersion {
    pub version: String,
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub prerelease: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VersionFacts {
    pub manifest: Value,
    pub bundle: bool,
    pub deprecated: Option<String>,
}

fn record_of(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

/// Published versions newer than the installed one, newest first.
pub fn newer_versions(answer: &Value, installed: &str) -> Result<Vec<PublishedVersion>, String> {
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
    let installed_version = Version::parse(installed).ok();
    let mut versions: Vec<Version> = listed
        .into_iter()
        .filter_map(|version| Version::parse(version).ok())
        .filter(|version| {
            installed_version
                .as_ref()
                .is_none_or(|installed| version > installed)
        })
        .collect();
    versions.sort_by(|a, b| b.cmp(a));
    versions.dedup();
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
    if let Some(engines) = fields.get("engines") {
        manifest.insert("engines".into(), engines.clone());
    }
    if let Some(peer) = fields.get("peerDependencies") {
        manifest.insert("peerDependencies".into(), peer.clone());
    }
    VersionFacts {
        manifest: Value::Object(manifest),
        bundle: fields
            .get("dsh")
            .and_then(Value::as_object)
            .is_some_and(|dsh| dsh.contains_key("bundle")),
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
    fn version_facts_defaults_identity() {
        let facts = version_facts(
            &serde_json::json!({"dsh":{"bundle":{"patch":"x"}},"deprecated":"no"}),
            "n",
            "1",
        );
        assert!(facts.bundle);
        assert_eq!(facts.manifest["name"], "n");
        assert_eq!(facts.deprecated.as_deref(), Some("no"));
    }
}
