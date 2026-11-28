//! POSIX-flavored `node:path` semantics used by the instruction oracle.
//!
//! The TypeScript implementation resolves, joins, and relativizes paths with
//! Node's posix rules on macOS/Linux. These helpers reproduce those exact
//! string semantics so reconciliation keys and display paths match byte for
//! byte.

/// Whether the path is absolute under posix rules.
pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/')
}

/// Normalize `.`/`..` segments and duplicate separators, Node-posix style.
pub fn normalize(path: &str) -> String {
    let absolute = is_absolute(path);
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if let Some(last) = segments.last()
                    && *last != ".."
                {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    let joined = segments.join("/");
    let mut out = String::new();
    if absolute {
        out.push('/');
    }
    out.push_str(&joined);
    if out.is_empty() {
        out.push_str(if absolute { "/" } else { "." });
    }
    // Node keeps a trailing slash only for the filesystem root.
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// Resolve segments right-to-left against the process working directory.
pub fn resolve(segments: &[&str]) -> String {
    let mut resolved = String::new();
    let mut resolved_absolute = false;
    for segment in segments.iter().rev() {
        if segment.is_empty() {
            continue;
        }
        if !resolved.is_empty() {
            resolved = format!("{segment}/{resolved}");
        } else {
            resolved = (*segment).to_string();
        }
        if is_absolute(segment) {
            resolved_absolute = true;
            break;
        }
    }
    if !resolved_absolute {
        let cwd = std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "/".to_string());
        if !resolved.is_empty() {
            resolved = format!("{cwd}/{resolved}");
        } else {
            resolved = cwd;
        }
    }
    normalize(&resolved)
}

/// Join segments and normalize the result, Node-posix style.
pub fn join(segments: &[&str]) -> String {
    let joined = segments
        .iter()
        .filter(|segment| !segment.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        return ".".to_string();
    }
    normalize(&joined)
}

/// The directory portion of a path, Node-posix style.
pub fn dirname(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        None => ".".to_string(),
        Some(0) => "/".to_string(),
        Some(index) => {
            let dir = trimmed[..index].trim_end_matches('/');
            if dir.is_empty() {
                "/".to_string()
            } else {
                dir.to_string()
            }
        }
    }
}

/// The final component of a path, Node-posix style.
pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        None => trimmed.to_string(),
        Some(index) => trimmed[index + 1..].to_string(),
    }
}

/// The path of `to` relative to `from`, Node-posix style.
pub fn relative(from: &str, to: &str) -> String {
    let from = resolve(&[from]);
    let to = resolve(&[to]);
    if from == to {
        return String::new();
    }
    let from_segments: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    let to_segments: Vec<&str> = to.split('/').filter(|part| !part.is_empty()).collect();
    let mut common = 0;
    while common < from_segments.len()
        && common < to_segments.len()
        && from_segments[common] == to_segments[common]
    {
        common += 1;
    }
    let mut parts: Vec<&str> = Vec::new();
    for _ in common..from_segments.len() {
        parts.push("..");
    }
    parts.extend_from_slice(&to_segments[common..]);
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_collapses_segments() {
        assert_eq!(normalize("/a/./b/../c/"), "/a/c");
        assert_eq!(normalize("a/../.."), "..");
        assert_eq!(normalize("/"), "/");
    }

    #[test]
    fn join_matches_node() {
        assert_eq!(join(&["/a", "b", "c"]), "/a/b/c");
        assert_eq!(join(&["/a", "..", "b"]), "/b");
    }

    #[test]
    fn dirname_matches_node() {
        assert_eq!(dirname("/a/b/c"), "/a/b");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
    }

    #[test]
    fn relative_matches_node() {
        assert_eq!(relative("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(relative("/a/b/c", "/a/b"), "..");
        assert_eq!(relative("/a/b", "/a/b"), "");
    }
}
