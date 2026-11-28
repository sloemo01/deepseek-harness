//! PATH probe for the native backend's Linux chooser binaries: one boot-time
//! sampled fact for the resolver, so an attended Linux host without
//! zenity/kdialog keeps the working `browse` interaction instead of a backend
//! whose every pick fails.
//!
//! Behavior port of `packages/host/directory-picker-auto/src/probe.ts`.

use std::path::{Path, PathBuf};

/// The chooser binaries the native backend can drive on Linux (zenity, KDialog fallback).
pub const LINUX_CHOOSER_BINARIES: [&str; 2] = ["zenity", "kdialog"];

/// Whether the current process may execute the candidate path.
///
/// Mirrors `accessSync(candidate, constants.X_OK)`: true only for an existing
/// executable file. On Unix this is a real `access(2)` with `X_OK`, which
/// honors the process's real credentials rather than the mode bits alone.
/// Elsewhere executability is not a filesystem property the oracle consults
/// (the probe is only consulted on Linux), so existence of a non-directory
/// entry is the closest reading.
pub fn can_execute(candidate: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(bytes) = CString::new(candidate.as_os_str().as_bytes()) else {
            // Paths with interior NUL cannot exist; accessSync would throw ENOENT-ish.
            return false;
        };
        // SAFETY: `bytes` is a valid NUL-terminated C string for the call's duration.
        unsafe { libc::access(bytes.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        candidate.is_file()
    }
}

/// The platform's PATH separator, matching `node:path`'s `delimiter`.
pub fn path_delimiter() -> char {
    if cfg!(windows) { ';' } else { ':' }
}

/// Scan a PATH value for one of the native backend's Linux chooser binaries.
///
/// Mirrors `hasLinuxChooserBinary`: the value is split on the platform
/// delimiter, empty segments are skipped, and each remaining directory is
/// probed for `zenity` then `kdialog` in order; the first executable hit wins.
///
/// * `path_value` - the `PATH` environment value (`None` or empty scans nothing).
/// * `is_executable` - executability predicate ([`can_execute`] in production;
///   injected for deterministic tests).
pub fn has_linux_chooser_binary(
    path_value: Option<&str>,
    is_executable: impl Fn(&Path) -> bool,
) -> bool {
    for dir in path_value.unwrap_or("").split(path_delimiter()) {
        if dir.is_empty() {
            continue;
        }
        for name in LINUX_CHOOSER_BINARIES {
            let candidate: PathBuf = Path::new(dir).join(name);
            if is_executable(&candidate) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn finds_a_chooser_binary_in_any_path_segment_skipping_empty_segments() {
        let seen = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let delimiter = path_delimiter();
        let path = ["", "/opt/none", "/usr/local/bin"].join(&delimiter.to_string());
        let found = has_linux_chooser_binary(Some(&path), |candidate| {
            seen.borrow_mut().push(candidate.to_path_buf());
            candidate == Path::new("/usr/local/bin").join("kdialog")
        });
        assert!(found);
        assert_eq!(
            *seen.borrow(),
            vec![
                Path::new("/opt/none").join("zenity"),
                Path::new("/opt/none").join("kdialog"),
                Path::new("/usr/local/bin").join("zenity"),
                Path::new("/usr/local/bin").join("kdialog"),
            ]
        );
    }

    #[test]
    fn reports_absence_when_no_segment_holds_a_chooser_binary() {
        let delimiter = path_delimiter();
        let two = ["/a", "/b"].join(&delimiter.to_string());
        assert!(!has_linux_chooser_binary(Some(&two), |_| false));
        assert!(!has_linux_chooser_binary(Some(""), |_| true));
        assert!(!has_linux_chooser_binary(None, |_| true));
    }

    #[cfg(unix)]
    #[test]
    fn can_execute_accepts_an_executable_file_and_rejects_an_absent_one() {
        let root = std::env::temp_dir().join(format!("dsh-picker-probe-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let binary = root.join("zenity");
        fs::write(&binary, "#!/bin/sh\n").unwrap();
        let mut permissions = fs::metadata(&binary).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&binary, permissions).unwrap();
        assert!(can_execute(&binary));
        assert!(!can_execute(&root.join("kdialog")));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn can_execute_rejects_a_non_executable_file() {
        let root =
            std::env::temp_dir().join(format!("dsh-picker-probe-noexec-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let binary = root.join("zenity");
        fs::write(&binary, "#!/bin/sh\n").unwrap();
        let mut permissions = fs::metadata(&binary).unwrap().permissions();
        permissions.set_mode(0o644);
        fs::set_permissions(&binary, permissions).unwrap();
        assert!(!can_execute(&binary));
        let _ = fs::remove_dir_all(&root);
    }
}
