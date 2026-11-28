//! Lexical path operations matching the Node.js `path` operations used by the
//! TypeScript fallback. The filesystem is deliberately not canonicalized:
//! `resolve`/`normalize` are string operations and symlink behavior is left to
//! the subsequent file read, exactly as in the oracle implementation.

/// Whether this build uses Node's `win32` path semantics.
pub(crate) const fn windows() -> bool {
    cfg!(windows)
}

/// Node `path.dirname` for the platform: strip the final component while
/// preserving the lexical spelling of the directory portion.
pub(crate) fn dirname(path: &str) -> String {
    if windows() {
        dirname_windows(path)
    } else {
        dirname_posix(path)
    }
}

fn dirname_posix(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    // Node's dirname scans backwards and cuts at the first separator reached
    // after a non-separator byte. Consecutive separators therefore remain part
    // of the directory spelling except the one directly before the basename;
    // a leading separator run is the root spelling and is preserved as `//`
    // when the cut lands inside it.
    let has_root = path.as_bytes()[0] == b'/';
    let bytes = path.as_bytes();
    let mut end = None;
    let mut matched_slash = true;
    for index in (1..bytes.len()).rev() {
        if bytes[index] == b'/' {
            if !matched_slash {
                end = Some(index);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None if has_root => "/".to_owned(),
        None => ".".to_owned(),
        Some(1) if has_root => "//".to_owned(),
        Some(end) => path[..end].to_owned(),
    }
}

fn dirname_windows(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let bytes = path.as_bytes();
    if bytes.len() == 1 {
        return if is_windows_separator(bytes[0]) {
            path.to_owned()
        } else {
            ".".to_owned()
        };
    }

    // Port of Node win32 dirname root handling. Unlike normalize/resolve,
    // dirname preserves the input's forward/backslash spelling.
    let mut root_end = None;
    let mut offset = 0;
    if is_windows_separator(bytes[0]) {
        root_end = Some(1);
        offset = 1;
        if is_windows_separator(bytes[1]) {
            let mut j = 2;
            let mut last = j;
            while j < bytes.len() && !is_windows_separator(bytes[j]) {
                j += 1;
            }
            if j < bytes.len() && j != last {
                last = j;
                while j < bytes.len() && is_windows_separator(bytes[j]) {
                    j += 1;
                }
                if j < bytes.len() && j != last {
                    last = j;
                    while j < bytes.len() && !is_windows_separator(bytes[j]) {
                        j += 1;
                    }
                    if j == bytes.len() {
                        return path.to_owned();
                    }
                    if j != last {
                        root_end = Some(j + 1);
                        offset = j + 1;
                    }
                }
            }
        }
    } else if bytes[0].is_ascii_alphabetic() && bytes.get(1) == Some(&b':') {
        let root = if bytes.len() > 2 && is_windows_separator(bytes[2]) {
            3
        } else {
            2
        };
        root_end = Some(root);
        offset = root;
    }

    let mut end = None;
    let mut matched_slash = true;
    for index in (offset..bytes.len()).rev() {
        if is_windows_separator(bytes[index]) {
            if !matched_slash {
                end = Some(index);
                break;
            }
        } else {
            matched_slash = false;
        }
    }

    let end = match (end, root_end) {
        (Some(end), _) => end,
        (None, Some(root_end)) => root_end,
        (None, None) => return ".".to_owned(),
    };
    path[..end].to_owned()
}

fn is_windows_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

/// Equivalent to `resolve(normalize(join(dist_root, decoded_path)))` for the
/// platform. `decoded_path` is normally the URL pathname and therefore starts
/// with `/`; unlike Rust's `Path::join`, Node's `join` concatenates it beneath
/// `dist_root` rather than replacing the root.
pub(crate) fn resolve_join(dist_root: &str, decoded_path: &str) -> String {
    if windows() {
        resolve_join_windows(dist_root, decoded_path)
    } else {
        resolve_join_posix(dist_root, decoded_path)
    }
}

fn resolve_join_posix(dist_root: &str, decoded_path: &str) -> String {
    let joined = if dist_root.is_empty() {
        decoded_path.to_owned()
    } else {
        format!("{dist_root}/{decoded_path}")
    };
    if joined.starts_with('/') {
        normalize_posix(&joined)
    } else {
        let cwd = std::env::current_dir()
            .ok()
            .and_then(|path| path.into_os_string().into_string().ok())
            .unwrap_or_else(|| "/".to_owned());
        normalize_posix(&format!("{cwd}/{joined}"))
    }
}

fn normalize_posix(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            segment => segments.push(segment),
        }
    }
    let body = segments.join("/");
    let mut result = if absolute {
        if body.is_empty() {
            "/".to_owned()
        } else {
            format!("/{body}")
        }
    } else if body.is_empty() {
        ".".to_owned()
    } else {
        body
    };
    // `path.resolve` removes trailing separators except at the filesystem root.
    while result.len() > 1 && result.ends_with('/') {
        result.pop();
    }
    result
}

fn resolve_join_windows(dist_root: &str, decoded_path: &str) -> String {
    let joined = if dist_root.is_empty() {
        decoded_path.to_owned()
    } else {
        format!("{dist_root}\\{decoded_path}")
    };
    let normalized = normalize_windows(&joined);
    if is_windows_absolute(&normalized) {
        normalized
    } else {
        // Configured dist indexes are absolute in production. This fallback is
        // for parity when tests exercise a relative spelling: Node resolve uses
        // the process cwd before applying the same lexical normalization.
        let cwd = std::env::current_dir()
            .ok()
            .and_then(|path| path.into_os_string().into_string().ok())
            .unwrap_or_else(|| "\\".to_owned());
        normalize_windows(&format!("{}\\{}", cwd.replace('/', "\\"), normalized))
    }
}

fn is_windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\')
        || path.starts_with('\\')
}

fn normalize_windows(path: &str) -> String {
    let path = path.replace('/', "\\");
    let bytes = path.as_bytes();

    let (root, rest, absolute) = if path.starts_with("\\\\") {
        // UNC roots are `\\server\share\`; neither `..` nor additional shares
        // may climb above that root. This covers the deployment forms Node
        // accepts for absolute dist paths without emulating every legacy DOS
        // device-path spelling.
        let mut parts = path[2..].split('\\').filter(|part| !part.is_empty());
        if let (Some(server), Some(share)) = (parts.next(), parts.next()) {
            let prefix_len = 2 + server.len() + 1 + share.len();
            (format!("\\\\{server}\\{share}"), &path[prefix_len..], true)
        } else {
            ("\\\\".to_owned(), &path[2..], true)
        }
    } else if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.get(2) == Some(&b'\\') {
            (path[..2].to_owned() + "\\", &path[3..], true)
        } else {
            (path[..2].to_owned(), &path[2..], false)
        }
    } else if path.starts_with('\\') {
        ("\\".to_owned(), &path[1..], true)
    } else {
        (String::new(), path.as_str(), false)
    };

    let mut segments: Vec<&str> = Vec::new();
    for segment in rest.split('\\') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            segment => segments.push(segment),
        }
    }

    let body = segments.join("\\");
    let mut result = if root.is_empty() {
        if body.is_empty() {
            ".".to_owned()
        } else {
            body
        }
    } else if body.is_empty() {
        root.trim_end_matches('\\').to_owned() + "\\"
    } else if root.ends_with('\\') {
        root + &body
    } else {
        root + "\\" + &body
    };
    while result.len() > root_len_windows(&result) && result.ends_with('\\') {
        result.pop();
    }
    result
}

fn root_len_windows(path: &str) -> usize {
    if path.starts_with("\\\\") {
        let parts: Vec<&str> = path[2..].split('\\').collect();
        if parts.len() >= 2 {
            return 2 + parts[0].len() + 1 + parts[1].len() + 1;
        }
        2
    } else if path.len() >= 3 && path.as_bytes()[1] == b':' {
        3
    } else {
        1
    }
}

/// Node `path.extname`, including its trailing-separator, leading-dot, and
/// exactly-`..` behavior. This is a byte-for-byte port of Node's reverse scan;
/// UTF-8 continuation bytes cannot equal ASCII `.` or a path separator, so the
/// byte scan carries the same state as Node's code-unit scan.
pub(crate) fn extname(path: &str) -> &str {
    let bytes = path.as_bytes();
    let mut start = 0;
    let mut start_dot = None;
    let mut start_part = 0;
    let mut end = None;
    let mut matched_slash = true;
    // 0 means no non-dot byte before the dot, 1 means only dots, and -1 means
    // an ordinary byte precedes the extension dot in its component.
    let mut pre_dot_state = 0;

    if windows() && bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        start = 2;
        start_part = 2;
    }

    for index in (start..bytes.len()).rev() {
        let byte = bytes[index];
        let separator = if windows() {
            is_windows_separator(byte)
        } else {
            byte == b'/'
        };
        if separator {
            if !matched_slash {
                start_part = index + 1;
                break;
            }
            continue;
        }
        if end.is_none() {
            matched_slash = false;
            end = Some(index + 1);
        }
        if byte == b'.' {
            if start_dot.is_none() {
                start_dot = Some(index);
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot.is_some() {
            pre_dot_state = -1;
        }
    }

    let (Some(start_dot), Some(end)) = (start_dot, end) else {
        return "";
    };
    if pre_dot_state == 0
        || (pre_dot_state == 1 && start_dot == end - 1 && start_dot == start_part + 1)
    {
        return "";
    }
    &path[start_dot..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_paths_match_node_resolve_join() {
        assert_eq!(resolve_join_posix("/tmp/dist", "/"), "/tmp/dist");
        assert_eq!(
            resolve_join_posix("/tmp/dist", "/app.js"),
            "/tmp/dist/app.js"
        );
        assert_eq!(resolve_join_posix("/tmp/dist", "/../x"), "/tmp/x");
        assert_eq!(resolve_join_posix("/tmp/dist", "/a/../b"), "/tmp/dist/b");
        assert_eq!(resolve_join_posix("/tmp/dist", "/a//"), "/tmp/dist/a");
    }

    #[test]
    fn dirname_is_lexical() {
        assert_eq!(dirname_posix("/tmp/./dist/index.html"), "/tmp/./dist");
        assert_eq!(dirname_posix("/tmp//dist/index.html"), "/tmp//dist");
        assert_eq!(
            dirname_posix("/tmp/dist/../dist/index.html"),
            "/tmp/dist/../dist"
        );
        assert_eq!(dirname_posix("/index.html"), "/");
        assert_eq!(dirname_posix("/tmp//index.html"), "/tmp/");
        assert_eq!(dirname_posix("//index.html"), "//");
        assert_eq!(dirname_posix("///index.html"), "//");
        assert_eq!(dirname_posix("/tmp///"), "/");
        assert_eq!(dirname_posix("foo/"), ".");
        assert_eq!(dirname_posix("foo//bar"), "foo/");
    }

    #[test]
    fn extension_matches_node_edge_cases() {
        assert_eq!(extname("a.js"), ".js");
        assert_eq!(extname("a"), "");
        assert_eq!(extname(".foo"), "");
        assert_eq!(extname("..foo"), ".foo");
        assert_eq!(extname("a."), ".");
        assert_eq!(extname("a.tar.gz"), ".gz");
        assert_eq!(extname(".."), "");
        assert_eq!(extname("..."), ".");
        assert_eq!(extname("a./"), ".");
        assert_eq!(extname("a.a/"), ".a");
        assert_eq!(extname("a/b/"), "");
    }
}
