//! Gesture-time path resolution for Chat-owned file references.

/// Whether a path uses a Windows drive or UNC prefix.
fn is_windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\'))
        || value.starts_with("\\\\")
}

/// Whether a path is absolute in either spelling the Host accepts.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || is_windows_style_path(path)
}

/// Resolve a Workspace-relative path into the Host-facing spelling used by path
/// operations. Leading `./` segments are dropped when joining; absent cwd keeps
/// the original spelling.
pub fn resolve_workspace_path(cwd: Option<&str>, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        return path.to_owned();
    }
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_owned();
    };
    let separator = if is_windows_style_path(cwd) && cwd.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let base = cwd.trim_end_matches(['/', '\\']);
    let mut relative = path;
    loop {
        let stripped = relative
            .strip_prefix("./")
            .or_else(|| relative.strip_prefix(".\\"))
            .or_else(|| relative.strip_prefix('/'))
            .or_else(|| relative.strip_prefix('\\'));
        match stripped {
            Some(next) => relative = next,
            None => break,
        }
    }
    format!("{base}{separator}{relative}")
}

/// Narrow session-directory facade. The sessions lane supplies the live working
/// directory at gesture time; this function captures only the session identity
/// resolver, never a stale cwd string.
pub trait SessionDirectoryFacade: Send + Sync {
    fn session_directory(&self, session_id: &str) -> Option<String>;
}

/// Bind path resolution to the originating Session.
pub fn session_file_path<'a>(
    sessions: Arc<dyn SessionDirectoryFacade + 'a>,
    session_id: impl Into<String>,
) -> impl Fn(&str) -> String + 'a {
    let session_id = session_id.into();
    move |path| resolve_workspace_path(sessions.session_directory(&session_id).as_deref(), path)
}

use std::sync::Arc;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_preserves_absolute_and_joins_relative_paths() {
        assert_eq!(
            resolve_workspace_path(Some("/repo"), "src/main.rs"),
            "/repo/src/main.rs"
        );
        assert_eq!(
            resolve_workspace_path(Some("/repo/"), "./src/./main.rs"),
            "/repo/src/./main.rs"
        );
        assert_eq!(resolve_workspace_path(None, "src/main.rs"), "src/main.rs");
        assert_eq!(resolve_workspace_path(Some("/repo"), "/tmp/x"), "/tmp/x");
        assert_eq!(
            resolve_workspace_path(Some("C:\\repo"), "src\\x"),
            "C:\\repo\\src\\x"
        );
    }
}
