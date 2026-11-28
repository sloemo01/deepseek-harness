//! Static preview materialization.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use dsh_experimental_webworker_runtime::units::u052a::fixture_manifest::{
    PREVIEW_FIXTURE_MANIFEST_FILE, PREVIEW_FIXTURE_MANIFEST_VERSION, PreviewFixtureManifest,
};

/// One copied public asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewAsset {
    pub source: PathBuf,
    pub target: PathBuf,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct PreviewResult {
    pub files: BTreeMap<PathBuf, Vec<u8>>,
    pub assets: Vec<PreviewAsset>,
    pub fixture_manifest: PreviewFixtureManifest,
}

/// Compose preview output in memory. The caller owns writing it, which keeps this library
/// deterministic and testable without hidden filesystem effects.
pub fn build_preview(public_directory: Option<&Path>) -> anyhow::Result<PreviewResult> {
    let mut files = BTreeMap::new();
    let mut assets = vec![];
    if let Some(directory) = public_directory {
        if directory.is_dir() {
            fn walk(
                root: &Path,
                directory: &Path,
                files: &mut BTreeMap<PathBuf, Vec<u8>>,
                assets: &mut Vec<PreviewAsset>,
            ) -> anyhow::Result<()> {
                for entry in fs::read_dir(directory)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir() {
                        walk(root, &entry.path(), files, assets)?;
                        continue;
                    }
                    if !entry.file_type()?.is_file() {
                        continue;
                    }
                    let bytes = fs::read(entry.path())?;
                    let relative = entry.path().strip_prefix(root)?.to_path_buf();
                    assets.push(PreviewAsset {
                        source: entry.path(),
                        target: relative.clone(),
                        bytes: bytes.len() as u64,
                    });
                    files.insert(relative, bytes);
                }
                Ok(())
            }
            walk(directory, directory, &mut files, &mut assets)?;
        }
    }
    let fixture_manifest = PreviewFixtureManifest {
        version: PREVIEW_FIXTURE_MANIFEST_VERSION,
        fixtures: vec![],
    };
    files.insert(
        PathBuf::from(PREVIEW_FIXTURE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&fixture_manifest)?,
    );
    files.insert(PathBuf::from("index.html"), br#"<!doctype html><meta charset="utf-8"><title>Webworker preview</title><div id="app"></div>"#.to_vec());
    files.insert(
        PathBuf::from("manifest.json"),
        serde_json::to_vec_pretty(
            &json!({"name":"DeepSeek Harness webworker preview","display":"standalone"}),
        )?,
    );
    Ok(PreviewResult {
        files,
        assets,
        fixture_manifest,
    })
}
