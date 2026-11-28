//! Orchestration model for ZIP and DMG lanes built from separate signed App copies.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One electron-builder artifact made from an already signed application.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPrepackagedArtifact {
    pub format: MacOSArtifactFormat,
    pub app_path: PathBuf,
    pub output: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacOSArtifactFormat {
    Dmg,
    Zip,
}

/// A signed macOS directory build and its final release destination.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacOSArtifactRequest {
    pub arch: String,
    pub version: String,
    pub artifacts_root: PathBuf,
}

/// Secret values that must be scrubbed from step diagnostics. This helper deliberately
/// returns values only to a redactor owned by integration, never logs them.
pub fn macos_packaging_secret_values(environment: &HashMap<String, String>) -> Vec<String> {
    let sensitive = regex::Regex::new(r"(?i)KEY|SECRET|TOKEN|PASSWORD|APPLE_ID").unwrap();
    environment
        .iter()
        .filter(|(name, _)| sensitive.is_match(name))
        .map(|(_, value)| value.clone())
        .collect()
}

/// Directory layout for the two independent notarization lanes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacOSArtifactLaneLayout {
    pub root: PathBuf,
    pub zip_app: PathBuf,
    pub dmg_app: PathBuf,
    pub zip_output: PathBuf,
    pub dmg_output: PathBuf,
}

pub fn macos_artifact_lane_layout(
    artifacts_root: &Path,
    app_name: &str,
) -> MacOSArtifactLaneLayout {
    let root = artifacts_root
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("notarization-{}", std::process::id()));
    MacOSArtifactLaneLayout {
        zip_app: root.join("zip").join(app_name),
        dmg_app: root.join("dmg").join(app_name),
        zip_output: root.join("zip-artifacts"),
        dmg_output: root.join("dmg-artifacts"),
        root,
    }
}

/// Electron-builder directory containing the signed app for one architecture.
pub fn macos_app_path(artifacts_root: &Path, arch: &str) -> PathBuf {
    artifacts_root
        .join(if arch == "arm64" { "mac-arm64" } else { "mac" })
        .join("DeepSeek Harness.app")
}

/// Final artifact filenames in the exact promotion order.
pub fn macos_artifact_filenames(version: &str, arch: &str, metadata_filename: &str) -> [String; 4] {
    let base = format!("deepseek-harness-{version}-mac-{arch}");
    [
        format!("{base}.dmg"),
        format!("{base}.zip"),
        format!("{base}.zip.blockmap"),
        metadata_filename.to_string(),
    ]
}

/// Lane outcomes are both settled before the first error is surfaced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MacOSLaneOutcome {
    ZipReady,
    DmgReady,
    Failed(String),
}

pub fn settle_macos_lanes(outcomes: [MacOSLaneOutcome; 2]) -> Result<(), String> {
    let failures = outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            MacOSLaneOutcome::Failed(error) => Some(error.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "desktop macOS packaging: artifact lanes failed: {}",
            failures.join("; ")
        ))
    }
}
