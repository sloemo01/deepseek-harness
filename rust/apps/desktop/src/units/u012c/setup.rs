//! macOS packaging-directory setup and cleanup.

use crate::units::u012b::common::*;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

pub const MACOS_INPUT_ROOTS: &[&str] = &[
    "cache",
    ".cargo",
    "Library/Caches/pnpm",
    ".local/share/pnpm/store",
    "Library/pnpm/store",
    "Library/Caches/node/corepack",
    ".cache/node/corepack",
];

pub const MACOS_DESKTOP_OUTPUT_ROOTS: &[&str] =
    &["apps/desktop/.desktop-build", "apps/desktop/dsh"];

pub const MACOS_NODE_OUTPUT_ROOTS: &[&str] = &[
    ".npm",
    ".cache/node-gyp",
    "Library/Caches/node-gyp",
    "node_modules",
];

fn valid_relative(relative: &str) -> bool {
    !relative.is_empty()
        && !relative.starts_with('/')
        && relative != "."
        && !relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
}

fn move_sidecars(
    root: &Path,
    input: &Path,
    output: &Path,
    permissions: &fs::Permissions,
) -> Result<()> {
    for sidecar in input.read_dir()? {
        let sidecar = sidecar?;
        let name = sidecar.file_name();
        let Some(name) = name.to_str() else { continue };
        if !(name.ends_with(".zip") || name.ends_with(".tgz") || name.ends_with(".tar")) {
            continue;
        }
        let metadata = fs::symlink_metadata(sidecar.path())?;
        if !metadata.is_file() {
            dsh_prelude::anyhow::bail!(
                "desktop packaging setup: unexpected sidecar file type: {}",
                sidecar.path().display()
            );
        }
        let target = output.join(name);
        fs::rename(sidecar.path(), &target).or_else(|_| {
            fs::copy(sidecar.path(), &target)?;
            fs::remove_file(sidecar.path())
        })?;
        fs::set_permissions(&target, permissions.clone())?;
    }
    let _ = root;
    Ok(())
}

fn flatten_subdirectory(input: &Path, output: &Path, permissions: &fs::Permissions) -> Result<()> {
    let mut entries = fs::read_dir(input)?.collect::<std::io::Result<Vec<_>>>()?;
    if entries.len() != 1 {
        return Ok(());
    }
    let entry = entries.remove(0);
    let metadata = fs::symlink_metadata(entry.path())?;
    if !metadata.is_dir() {
        return Ok(());
    }
    let name = entry.file_name();
    for child in fs::read_dir(entry.path())? {
        let child = child?;
        let target = output.join(child.file_name());
        if target.exists() {
            if fs::symlink_metadata(&target)?.is_dir()
                && fs::symlink_metadata(child.path())?.is_dir()
            {
                fs::remove_dir_all(&target)?;
            } else {
                fs::remove_file(&target)?;
            }
        }
        if fs::rename(child.path(), &target).is_err() {
            if fs::symlink_metadata(child.path())?.is_dir() {
                copy_dir(&child.path(), &target).map_err(|error| {
                    std::io::Error::new(std::io::ErrorKind::Other, error.to_string())
                })?;
                fs::remove_dir_all(child.path())?;
            } else {
                fs::copy(child.path(), &target)?;
                fs::remove_file(child.path())?;
            }
        }
    }
    fs::remove_dir_all(entry.path())?;
    let _ = name;
    let _ = permissions;
    Ok(())
}

fn copy_dir(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target_path = target.join(entry.file_name());
        let metadata = fs::symlink_metadata(entry.path())?;
        if metadata.is_dir() {
            copy_dir(&entry.path(), &target_path)?;
        } else if metadata.is_file() {
            fs::copy(entry.path(), target_path)?;
        }
    }
    Ok(())
}

pub fn setup_macos_packaging_directories(
    home: &Path,
    work: &Path,
    input: &Path,
    output: &Path,
    node: bool,
) -> Result<()> {
    if input
        .file_name()
        .is_some_and(|name| name == "input" || name == "outputs")
    {
        dsh_prelude::anyhow::bail!(
            "desktop packaging setup: input and output cannot be the packaging root itself"
        );
    }
    let mut permissions = fs::metadata(home)?.permissions();
    permissions.set_mode(0o700);
    let roots: &[&str] = if node {
        MACOS_NODE_OUTPUT_ROOTS
    } else {
        MACOS_INPUT_ROOTS
    };
    for relative in roots {
        if !valid_relative(relative) {
            dsh_prelude::anyhow::bail!("desktop packaging setup: invalid managed path: {relative}");
        }
        let input_path = home.join(relative);
        let output_path = if node {
            work.join(relative)
        } else {
            output.join(relative)
        };
        if input_path.exists() {
            let metadata = fs::symlink_metadata(&input_path)?;
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                dsh_prelude::anyhow::bail!(
                    "desktop packaging setup: unexpected input type: {}",
                    input_path.display()
                );
            }
            fs::create_dir_all(&output_path)?;
            move_sidecars(&input_path, &input_path, &output_path, &permissions)?;
            if !node && input_path.parent().is_some_and(|parent| parent == home) {
                flatten_subdirectory(&input_path, &output_path, &permissions)?;
            }
            fs::rename(
                &input_path,
                &input_path.with_extension("dsh-setup-original"),
            )
            .or_else(|error| {
                let _ = error;
                fs::remove_dir_all(&input_path)
            })?;
        }
        if let Some(parent) = input_path.parent() {
            fs::create_dir_all(parent)?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&output_path, &input_path)?;
    }
    let node_modules = if node {
        work.join("node_modules")
    } else {
        output.join("node_modules")
    };
    fs::create_dir_all(&node_modules)?;
    fs::set_permissions(&node_modules, permissions)?;
    if !node {
        for relative in MACOS_DESKTOP_OUTPUT_ROOTS {
            let target = output.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if !target.exists() {
                fs::create_dir_all(&target)?;
            }
        }
    }
    let _ = input;
    Ok(())
}

pub fn cleanup_macos_packaging_directories(home: &Path, output: &Path, node: bool) -> Result<()> {
    for relative in if node {
        MACOS_NODE_OUTPUT_ROOTS
    } else {
        MACOS_INPUT_ROOTS
    } {
        let input_path = home.join(relative);
        let original = input_path.with_extension("dsh-setup-original");
        let metadata = fs::symlink_metadata(&input_path);
        if let Ok(metadata) = metadata {
            if metadata.file_type().is_symlink() {
                fs::remove_file(&input_path)?;
            }
        }
        if original.exists() {
            fs::rename(&original, &input_path)?;
        }
    }
    if !node {
        let _ = fs::remove_dir_all(output.join("node_modules"));
    }
    Ok(())
}
