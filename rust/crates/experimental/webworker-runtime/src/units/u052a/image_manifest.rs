//! Manifest carried at `config/vfs-manifest.json` inside every VFS image.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::image_layout::LOWERING_VERSION;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageLazyFile {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageLazyArchive {
    pub archive: String,
    pub files: Vec<ImageLazyFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageManifest {
    pub root: String,
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    pub lowered: String,
    #[serde(rename = "javascriptEntries")]
    pub javascript_entries: u64,
    #[serde(rename = "visitedEntries")]
    pub visited_entries: u64,
    #[serde(rename = "rewrittenEntries")]
    pub rewritten_entries: u64,
    #[serde(default)]
    pub lazy: Vec<ImageLazyArchive>,
}

fn error(path: &str, detail: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("webworker image manifest {path}: {detail}")
}

/// Parse and validate the exact manifest claim. Unknown fields are refused because they can
/// silently change image semantics between packer and runtime versions.
pub fn parse_image_manifest(value: Value, path: &str) -> anyhow::Result<ImageManifest> {
    let manifest: ImageManifest =
        serde_json::from_value(value).map_err(|cause| error(path, cause))?;
    if manifest.root.is_empty() || !manifest.root.starts_with('/') || manifest.root.len() > 256 {
        return Err(error(path, "root must be an absolute virtual path"));
    }
    if manifest.profile.trim().is_empty() {
        return Err(error(path, "profile is required"));
    }
    if manifest.lowered != LOWERING_VERSION {
        return Err(error(
            path,
            format!(
                "was packed against module lowering {:?}, while this runtime requires {:?}; repack the image",
                manifest.lowered, LOWERING_VERSION,
            ),
        ));
    }
    for archive in &manifest.lazy {
        if archive.archive.starts_with('/')
            || archive
                .archive
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(error(
                path,
                format!(
                    "lazy archive {:?} is not a safe relative path",
                    archive.archive
                ),
            ));
        }
        if archive.files.is_empty() {
            return Err(error(
                path,
                format!("lazy archive {:?} carries no files", archive.archive),
            ));
        }
        for file in &archive.files {
            if file.path.starts_with('/')
                || file
                    .path
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err(error(
                    path,
                    format!("lazy file {:?} is not root-relative", file.path),
                ));
            }
        }
    }
    Ok(manifest)
}

pub fn encode_image_manifest(manifest: &ImageManifest) -> serde_json::Result<String> {
    serde_json::to_string_pretty(manifest).map(|text| format!("{text}\n"))
}
