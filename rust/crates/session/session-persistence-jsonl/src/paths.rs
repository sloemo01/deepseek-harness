//! UTF-16 code-unit path encoding and directory layout for JSONL Session artifacts.
//!
//! Matches `packages/session/session-persistence-jsonl/src/format.ts:199-270`.

use dsh_core::ids::SessionId;
use dsh_session_session_persistence::SessionPersistenceError;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn is_safe_literal_code_unit(code: u16) -> bool {
    if code >= 128 {
        return false;
    }
    let b = code as u8;
    b != b'~' && (b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Encode an arbitrary string as a single safe path segment, injectively over
/// all UTF-16 code units (matching JS `encodeSegment`).
pub fn encode_segment(raw: &str) -> Result<String, SessionPersistenceError> {
    if raw.is_empty() {
        return Err(SessionPersistenceError::InvalidArgument(
            "cannot encode an empty path segment".into(),
        ));
    }
    if raw == "." {
        return Ok("~002E".into());
    }
    if raw == ".." {
        return Ok("~002E~002E".into());
    }
    let mut out = String::with_capacity(raw.len());
    for code in raw.encode_utf16() {
        if is_safe_literal_code_unit(code) {
            out.push((code as u8) as char);
        } else {
            let _ = write!(out, "~{code:04X}");
        }
    }
    Ok(out)
}

/// Build the readable directory key for a project path (`--<slug[0..251]>--`).
pub fn project_key(cwd: &str) -> Result<String, SessionPersistenceError> {
    if cwd.is_empty() {
        return Err(SessionPersistenceError::InvalidArgument(
            "cannot encode an empty project path".into(),
        ));
    }
    let mut readable = String::with_capacity(cwd.len());
    let mut separator_run = false;
    for code in cwd.encode_utf16() {
        if matches!(code, 0x002F | 0x005C | 0x003A) {
            // '/', '\\', ':'
            if !separator_run {
                readable.push('-');
            }
            separator_run = true;
        } else if is_safe_literal_code_unit(code) {
            readable.push((code as u8) as char);
            separator_run = false;
        } else {
            let _ = write!(readable, "~{code:04X}");
            separator_run = false;
        }
    }
    let trimmed = readable.trim_start_matches('-');
    let slug = if trimmed.is_empty() { "root" } else { trimmed };
    let bounded = &slug[..slug.len().min(251)];
    Ok(format!("--{bounded}--"))
}

/// Project directory beneath `root`; `None` selects `_no-cwd`.
pub fn project_dir(root: &Path, cwd: Option<&str>) -> Result<PathBuf, SessionPersistenceError> {
    match cwd {
        None => Ok(root.join("_no-cwd")),
        Some(dir) => Ok(root.join(project_key(dir)?)),
    }
}

/// Session directory beneath its project directory.
pub fn session_dir(
    root: &Path,
    cwd: Option<&str>,
    id: &SessionId,
) -> Result<PathBuf, SessionPersistenceError> {
    Ok(project_dir(root, cwd)?.join(encode_segment(id.as_str())?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_segments_with_utf16_surrogates_and_traversal_guards() {
        assert_eq!(encode_segment(".").unwrap(), "~002E");
        assert_eq!(encode_segment("..").unwrap(), "~002E~002E");
        assert_eq!(encode_segment("abc-123_4.5").unwrap(), "abc-123_4.5");
        assert_eq!(encode_segment("a/b~c").unwrap(), "a~002Fb~007Ec");
        // Non-BMP emoji U+1F600 encodes as UTF-16 surrogate pair D83D DE00.
        assert_eq!(encode_segment("😀").unwrap(), "~D83D~DE00");
        assert!(encode_segment("").is_err());
    }

    #[test]
    fn builds_project_key_and_session_dir() {
        assert_eq!(project_key("/").unwrap(), "--root--");
        assert_eq!(
            project_key("/Users/devin/my repo").unwrap(),
            "--Users-devin-my~0020repo--"
        );
        assert_eq!(project_key(r"C:\Users\devin").unwrap(), "--C-Users-devin--");
        assert_eq!(
            project_dir(Path::new("/root"), None).unwrap(),
            PathBuf::from("/root/_no-cwd")
        );
        assert_eq!(
            session_dir(Path::new("/root"), Some("/app"), &SessionId::from("s/1")).unwrap(),
            PathBuf::from("/root/--app--/s~002F1")
        );
    }
}
