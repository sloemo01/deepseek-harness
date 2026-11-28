//! Package directory and resource canonicalization.
//!
//! Rust has no `pkg` virtual filesystem carrier. The public functions implement
//! the ordinary native-realpath behavior exactly; the explicit `_with_packaged`
//! forms preserve the packaged-carrier branch for carriers that report it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Whether the current runtime carrier owns a packaged virtual module filesystem.
///
/// A native Rust executable is not a `pkg` process, so this is ordinarily false.
/// The explicit packaged variants below keep the branch available to a carrier
/// integration that can establish this fact.
pub fn is_packaged_executable() -> bool {
    false
}

/// Resolve a directory through the active carrier's filesystem implementation.
pub fn real_module_directory(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    real_module_directory_with_packaged(path, is_packaged_executable())
}

/// Resolve a directory through the filesystem implementation selected by `packaged`.
pub fn real_module_directory_with_packaged(
    path: impl AsRef<Path>,
    _packaged: bool,
) -> io::Result<PathBuf> {
    // Both Node realpath implementations coincide for directories on supported
    // native filesystems. The difference exists only inside pkg's virtual file carrier.
    fs::canonicalize(path)
}

/// Canonicalize a module resource, preserving physical file aliases.
///
/// In the packaged-carrier case, archive files are symlink-free and support
/// stat/read while their containing directories support realpath. The file
/// itself is therefore reattached to its canonical directory instead of being
/// canonicalized through the virtual filesystem.
pub fn real_module_file(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    real_module_file_with_packaged(path, is_packaged_executable())
}

/// Canonicalize a module resource for an explicitly selected carrier kind.
pub fn real_module_file_with_packaged(
    path: impl AsRef<Path>,
    packaged: bool,
) -> io::Result<PathBuf> {
    let path = path.as_ref();
    let symbolic = fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false);
    if !packaged || symbolic {
        fs::canonicalize(path)
    } else {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
        Ok(real_module_directory_with_packaged(parent, true)?.join(name))
    }
}
