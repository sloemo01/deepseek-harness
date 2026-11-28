//! CI artifact archive verification and staging behavior.

use super::{common::*, publication::*};
use dsh_prelude::anyhow::bail;
use std::path::{Path, PathBuf};

pub async fn verify_desktop_archive(env: &Environment) -> Result<Vec<String>> {
    if env
        .get("RUNNER_NAME")
        .is_none_or(|runner| Some(runner) != env.get("DESKTOP_PACKAGE_RUNNER"))
    {
        bail!("desktop archival: wrong original machine");
    }
    let root = desktop_releases_root(env)?;
    let run_id = env.get("GITHUB_RUN_ID").map(String::as_str).unwrap_or("");
    let attempt = env
        .get("DESKTOP_PACKAGE_ATTEMPT")
        .map(String::as_str)
        .unwrap_or("");
    let expected = retained_desktop_path(&root, run_id, attempt)?;
    if env.get("DESKTOP_RETAINED_DIRECTORY").map(PathBuf::from) != Some(expected) {
        bail!("desktop archival: retained directory differs from original build");
    }
    let manifest = verify_retained_desktop_release(&root, run_id, attempt).await?;
    if manifest.source.repository
        != env
            .get("GITHUB_REPOSITORY")
            .map(String::as_str)
            .unwrap_or("")
        || manifest.source.runner_name != env.get("RUNNER_NAME").map(String::as_str).unwrap_or("")
    {
        bail!("desktop archival: retained source does not match repository or machine");
    }
    Ok(std::iter::once("manifest.json".to_owned())
        .chain(manifest.files.into_iter().map(|file| file.name))
        .collect())
}

#[derive(Clone, Debug)]
pub struct ArchivePlan {
    pub metadata_path: PathBuf,
    pub outputs: Vec<(String, String)>,
    pub installers: Vec<PathBuf>,
    pub archived: Vec<String>,
}

/// Compute the exact output keys and split-artifact layout used by the Actions
/// entrypoint. Byte copying and system bsdtar invocation remain caller-owned in
/// the native shell integration.
pub fn plan_desktop_archive(
    name: &str,
    directory: impl AsRef<Path>,
    staging: impl AsRef<Path>,
    files: &[String],
    split_macos: bool,
) -> Result<ArchivePlan> {
    if name.is_empty()
        || !name.ends_with(".zip")
        || !name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'_' | b'-'))
    {
        bail!("desktop archival: invalid ZIP output settings");
    }
    let installers: Vec<String> = if split_macos {
        files
            .iter()
            .filter(|file| file.ends_with(".dmg") || file.ends_with(".zip"))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    if split_macos
        && (installers.len() != 2
            || !installers.iter().any(|file| file.ends_with(".dmg"))
            || !installers.iter().any(|file| file.ends_with(".zip")))
    {
        bail!("desktop archival: split macOS artifacts require one DMG and one update ZIP");
    }
    let base = &name[..name.len() - 4];
    let staging = staging.as_ref();
    let path = staging.join(if split_macos {
        format!("{base}-metadata.zip")
    } else {
        name.to_owned()
    });
    let mut outputs = vec![(
        if split_macos { "metadata-path" } else { "path" }.to_owned(),
        path.to_string_lossy().into_owned(),
    )];
    let mut installer_paths = Vec::new();
    for file in &installers {
        let kind = if file.ends_with(".dmg") {
            "dmg"
        } else {
            "update"
        };
        let filename = format!(
            "{base}{}",
            if kind == "dmg" { ".dmg" } else { "-update.zip" }
        );
        let destination = staging.join(&filename);
        installer_paths.push(destination.clone());
        outputs.push((
            format!("{kind}-path"),
            destination.to_string_lossy().into_owned(),
        ));
        outputs.push((format!("{kind}-name"), filename));
    }
    if split_macos {
        outputs.push(("metadata-name".to_owned(), format!("{base}-metadata.zip")));
    }
    let directory = directory.as_ref();
    Ok(ArchivePlan {
        metadata_path: path,
        outputs,
        installers: installers.iter().map(|file| directory.join(file)).collect(),
        archived: files
            .iter()
            .filter(|file| !installers.contains(file))
            .cloned()
            .collect(),
    })
}
