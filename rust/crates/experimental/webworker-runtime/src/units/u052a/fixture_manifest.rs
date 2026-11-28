//! Preview fixture manifest validation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PREVIEW_FIXTURE_MANIFEST_VERSION: u32 = 1;
pub const PREVIEW_FIXTURE_MANIFEST_FILE: &str = "fixtures.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewLink {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewFixtureManifestEntry {
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub links: Vec<PreviewLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewFixtureManifest {
    pub version: u32,
    pub fixtures: Vec<PreviewFixtureManifestEntry>,
}

pub fn parse_preview_fixture_manifest(value: Value) -> anyhow::Result<PreviewFixtureManifest> {
    let manifest: PreviewFixtureManifest = serde_json::from_value(value)
        .map_err(|error| anyhow::anyhow!("preview fixture manifest: {error}"))?;
    if manifest.version != PREVIEW_FIXTURE_MANIFEST_VERSION {
        anyhow::bail!(
            "preview fixture manifest: unsupported version {}",
            manifest.version
        );
    }
    for entry in &manifest.fixtures {
        if entry.path.starts_with('/')
            || entry
                .path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            anyhow::bail!(
                "preview fixture manifest: fixture path {:?} must stay relative",
                entry.path
            );
        }
        if entry.title.trim().is_empty() {
            anyhow::bail!(
                "preview fixture manifest: fixture {:?} needs a title",
                entry.path
            );
        }
        for link in &entry.links {
            if link.label.trim().is_empty()
                || !(link.url.starts_with("https://") || link.url.starts_with("http://"))
            {
                anyhow::bail!(
                    "preview fixture manifest: invalid link for {:?}",
                    entry.path
                );
            }
        }
    }
    Ok(manifest)
}
