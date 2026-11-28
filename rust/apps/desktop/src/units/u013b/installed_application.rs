//! Freeze and verify application files for installed-update qualification.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

fn sha256_file(path: &Path) -> io::Result<String> {
    Ok(hex::encode(Sha256::digest(fs::read(path)?)))
}

fn application_files(root: &Path) -> io::Result<Vec<String>> {
    fn walk(root: &Path, directory: &Path, files: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.is_dir() {
                walk(root, &path, files)?;
            } else if metadata.is_file() {
                files.push(relative);
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "installed update: application links and special files cannot be frozen",
                ));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(root, root, &mut files)?;
    Ok(files)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledApplicationFile {
    pub path: String,
    pub sha256: String,
}

/// Validate one frozen inventory entry path and hash.
pub fn valid_installed_application_inventory_entry(path: &str, sha256: &str) -> bool {
    let path_valid = !path.contains('\\')
        && !path.contains(':')
        && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
        && (path == "lib/welcome/design-platform.css"
            || regex::Regex::new(r"^(?:lib/[^/]+\.(?:js|cjs)|renderer/.+|qualification-bootstrap\.mjs|installed-update-identity\.mjs)$")
                .unwrap()
                .is_match(path));
    path_valid
        && regex::Regex::new(r"^[a-f0-9]{64}$")
            .unwrap()
            .is_match(sha256)
}

/// Verify frozen application bytes before selecting them for a package.
pub fn verify_installed_update_application_files(
    directory: &Path,
    inventory: &[InstalledApplicationFile],
) -> Result<PathBuf, String> {
    if inventory.is_empty() {
        return Err("installed update: missing application file inventory".into());
    }
    let files_root = directory.join("files");
    let mut paths = std::collections::HashSet::new();
    for entry in inventory {
        if !valid_installed_application_inventory_entry(&entry.path, &entry.sha256)
            || !paths.insert(entry.path.clone())
        {
            return Err("installed update: invalid application file inventory".into());
        }
        if sha256_file(&files_root.join(&entry.path)).map_err(|e| e.to_string())? != entry.sha256 {
            return Err("installed update: frozen application file changed".into());
        }
    }
    let actual = application_files(&files_root).map_err(|e| e.to_string())?;
    if actual.len() != paths.len()
        || actual.iter().any(|path| !paths.contains(path))
        || [
            "lib/main.js",
            "lib/welcome/design-platform.css",
            "qualification-bootstrap.mjs",
            "installed-update-identity.mjs",
        ]
        .iter()
        .any(|path| !paths.contains(*path))
    {
        return Err(
            "installed update: frozen application inventory has missing or additional files".into(),
        );
    }
    Ok(files_root)
}

/// Select shipped application paths in the oracle's sorted order. The caller provides
/// regular top-level built module filenames; renderer files are recursively inventoried.
pub fn installed_update_application_paths(
    source: &Path,
    module_names: &[String],
) -> Result<Vec<String>, String> {
    let mut paths = module_names
        .iter()
        .filter(|name| regex::Regex::new(r"\.(?:js|cjs)$").unwrap().is_match(name))
        .map(|name| format!("lib/{name}"))
        .collect::<Vec<_>>();
    paths.extend(
        application_files(&source.join("renderer"))
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|path| format!("renderer/{path}")),
    );
    paths.push("lib/welcome/design-platform.css".into());
    paths.sort();
    for required in [
        "lib/main.js",
        "lib/preload-app.cjs",
        "lib/preload-mandatory.cjs",
        "lib/preload-update-dialog.cjs",
    ] {
        if !paths.iter().any(|path| path == required) {
            return Err(
                "installed update: rebuild Desktop before freezing application files".into(),
            );
        }
    }
    Ok(paths)
}
