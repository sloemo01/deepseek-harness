//! Suggest build versions after published or local sequence numbers.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use dsh_prelude::async_trait;

use super::build_version::{artifact_version, suggest_desktop_build_version_from_taken};

pub const LISTING_DEADLINE_MS: u64 = 8_000;
pub const LISTING_PAGE_SIZE: u32 = 1000;

/// Inputs that decide which versions are already taken.
pub struct DesktopBuildVersionSuggestionOptions {
    pub product_version: String,
    pub target: String,
    pub environment: HashMap<String, String>,
    pub date: Option<String>,
    pub artifacts_root: std::path::PathBuf,
}

/// Read versions parsed from artifact names in one output directory.
pub fn local_versions(artifacts_root: &Path) -> Vec<String> {
    fs::read_dir(artifacts_root)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .filter_map(|name| artifact_version(&name).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Remote listing seam. Returning `None` means no complete answer was available;
/// partial listings must never contribute sequence numbers.
#[async_trait]
pub trait DesktopBuildVersionListing: Send + Sync {
    async fn versions(&self, options: &DesktopBuildVersionSuggestionOptions)
    -> Option<Vec<String>>;
}

/// Suggest the next build version, preferring a complete remote answer and falling
/// back to the local scan exactly as the oracle does.
pub async fn suggest_desktop_build_version(
    options: &DesktopBuildVersionSuggestionOptions,
    remote: &impl DesktopBuildVersionListing,
    date: &str,
) -> Result<String, String> {
    let published = remote.versions(options).await;
    let taken = published
        .clone()
        .unwrap_or_else(|| local_versions(&options.artifacts_root));
    let suggestion =
        suggest_desktop_build_version_from_taken(&options.product_version, date, &taken)?;
    let used = taken.len();
    println!(
        "desktop package: numbering {suggestion} after {used} {}{} for {}{}.*",
        if published.is_none() {
            "local artifact"
        } else {
            "published build"
        },
        if used == 1 { "" } else { "s" },
        super::build_version::desktop_build_version_prefix(&options.product_version)?,
        date
    );
    Ok(suggestion)
}
