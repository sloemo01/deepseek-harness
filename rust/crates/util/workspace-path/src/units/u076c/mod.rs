//! Rust port of `packages/util/workspace-path` (unit `u076c`).
//!
//! Workspace path and display helpers plus the `dsh-resource://file/…` address
//! grammar: how a file is named across the Sidebar and the resource model,
//! built and parsed without touching a filesystem.

/// Whether a path uses a Windows drive or UNC prefix.
fn is_windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\'))
        || value.starts_with("\\\\")
}

/// Whether a path is absolute in either spelling the Host accepts: POSIX
/// (`/a/b`) or Windows drive or UNC.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || is_windows_style_path(path)
}

/// Resolve a Workspace-relative path into the Host-facing spelling used by
/// path operations. Leading `./` segments are dropped when joining; returns an
/// absolute path when a Workspace root is available, otherwise the original.
pub fn resolve_workspace_path(cwd: Option<&str>, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        return path.to_string();
    }
    let cwd = match cwd {
        Some(cwd) if !cwd.is_empty() => cwd,
        _ => return path.to_string(),
    };
    let separator = if is_windows_style_path(cwd) && cwd.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let base = cwd.trim_end_matches(['/', '\\']);
    let mut relative = path;
    loop {
        let trimmed = relative.trim_start_matches(['/', '\\']);
        let stripped = trimmed.strip_prefix('.').unwrap_or(trimmed);
        // Drop leading `./` or `.`+separator segments, mirroring /^(?:\.?[/\\])+/
        if stripped.len() != trimmed.len()
            && (stripped.starts_with('/') || stripped.starts_with('\\'))
        {
            relative = stripped;
            continue;
        }
        if trimmed.len() != relative.len() {
            relative = trimmed;
            continue;
        }
        break;
    }
    format!("{base}{separator}{relative}")
}

/// Abbreviate a POSIX home directory for display: `~` or `~/…` for the POSIX
/// home and its descendants, otherwise `path` unchanged.
pub fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let home = match home {
        Some(home) if !home.is_empty() => home,
        _ => return path.to_string(),
    };
    if is_windows_style_path(path) || is_windows_style_path(home) {
        return path.to_string();
    }
    let root = home.trim_end_matches('/');
    if root.is_empty() || root == "/" {
        return path.to_string();
    }
    if path.trim_end_matches('/') == root {
        return "~".to_string();
    }
    if let Some(rest) = path.strip_prefix(root) {
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// Read the final non-empty segment of a Workspace path for display.
/// Returns an empty string for a separator-only path.
pub fn workspace_title_of(path: &str) -> String {
    path_parts_of(path).name
}

/// Split a path for display: the directories through their last separator, and
/// the final segment after it. Both `/` and `\` separate; trailing separators
/// are dropped first, so a directory path names its own last segment. A path
/// with no separator, or a separator-only path, is all name.
pub fn path_parts_of(path: &str) -> PathParts {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return PathParts {
            directory: String::new(),
            name: path.to_string(),
        };
    }
    let cut = trimmed
        .rfind(['/', '\\'])
        .map(|index| index + 1)
        .unwrap_or(0);
    PathParts {
        directory: trimmed[..cut].to_string(),
        name: trimmed[cut..].to_string(),
    }
}

/// Display split of a path: directory prefix (possibly empty) and final segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathParts {
    /// Directory prefix through its last separator, possibly empty.
    pub directory: String,
    /// Final segment.
    pub name: String,
}

/// Strip the workspace root from a workspace-rooted absolute path (display only).
pub fn relativize_to_cwd(text: &str, cwd: Option<&str>) -> String {
    let cwd = match cwd {
        Some(cwd) if !cwd.is_empty() => cwd,
        _ => return text.to_string(),
    };
    let root = cwd.trim_end_matches(['/', '\\']);
    for sep in ['/', '\\'] {
        let prefix = format!("{root}{sep}");
        if let Some(rest) = text.strip_prefix(&prefix) {
            return rest.to_string();
        }
    }
    text.to_string()
}

/// Address a decoded absolute file path through the authenticated file route.
/// Returns `None` for unsupported transports and non-absolute paths.
pub fn file_media_url(base: &str, path: &str) -> Option<String> {
    let supported_base = base.starts_with("http:")
        || base.starts_with("https:")
        || base.starts_with("dsh-app://app/");
    if !supported_base
        || !is_absolute_workspace_path(path)
        || path.starts_with("//")
        || path.starts_with("\\\\")
        || path.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f)
    {
        return None;
    }
    let encoded = encode_uri_component(path);
    let joined = join_url(base, &format!("api/file?path={encoded}"));
    Some(joined)
}

/// Join a URL path against a base the way `new URL(path, base)` does for a
/// path without a leading slash: the base's last segment is replaced.
fn join_url(base: &str, path: &str) -> String {
    let base = base.strip_suffix('#').unwrap_or(base);
    // Strip query/fragment from base, then resolve relative to its directory.
    let end = base.find(['?', '#']).unwrap_or(base.len());
    let trimmed = &base[..end];
    let slash = trimmed.rfind('/').map(|i| i + 1).unwrap_or(0);
    format!("{}{path}", &trimmed[..slash])
}

// ---------------------------------------------------------------------------
// file-address.ts: the `dsh-resource://file/…` address grammar.
// ---------------------------------------------------------------------------

/// A file resource address, in one of two scopes. See the TypeScript module
/// documentation for the grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileAddress {
    /// `dsh-resource://file/session/<sessionId>/<path>` — resolved by the Host
    /// against that Session's workspace root.
    Session {
        /// The Session whose Host workspace resolves the path.
        session_id: String,
        /// Absolute or workspace-relative `/`-separated path.
        path: String,
    },
    /// `dsh-resource://file/absolute/<path>` — a sessionless absolute path:
    /// `/a/b` on POSIX, `C:/a/b` for a Windows drive, `//server/share/a` for UNC.
    Absolute {
        /// Absolute `/`-separated path.
        path: String,
    },
}

/// The scheme and type every file address opens with.
const FILE_ADDRESS_PREFIX: &str = "dsh-resource://file/";

/// Percent-encode one segment the way `encodeURIComponent` does: everything
/// except unreserved ASCII characters is UTF-8 percent-encoded.
fn encode_uri_component(segment: &str) -> String {
    const UNRESERVED: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()";
    let mut out = String::new();
    for byte in segment.as_bytes() {
        if UNRESERVED.contains(byte) {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Component-encode one id or path segment, keeping `:` literal for drive letters.
fn encode_segment(segment: &str) -> String {
    encode_uri_component(segment).replace("%3A", ":")
}

/// Encode a `/`-separated path segment by segment.
fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Percent-decode one segment; returns `None` on a malformed escape or invalid
/// UTF-8, matching `decodeURIComponent` throwing `URIError`.
fn decode_segment(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            let value = u8::from_str_radix(hex, 16).ok()?;
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether a decoded first path segment is a Windows drive (`C:`).
fn is_drive_segment(segment: Option<&str>) -> bool {
    match segment {
        Some(segment) => {
            segment.len() == 2
                && segment.as_bytes()[0].is_ascii_alphabetic()
                && segment.as_bytes()[1] == b':'
        }
        None => false,
    }
}

/// Build the address of a file read through one Session. Backslashes are
/// normalized to `/` and leading `./` prefixes are dropped.
pub fn session_file_address(session_id: &str, path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut rest = normalized.as_str();
    while let Some(stripped) = rest.strip_prefix("./") {
        rest = stripped;
    }
    format!(
        "{FILE_ADDRESS_PREFIX}session/{}/{}",
        encode_segment(session_id),
        encode_path(rest)
    )
}

/// Build the address of a file by its absolute path. Backslashes are
/// normalized to `/` and the leading `/` is dropped, except that a UNC path
/// keeps one empty first segment.
pub fn absolute_file_address(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let unc = normalized.starts_with("//");
    let absolute = normalized.trim_start_matches('/');
    format!(
        "{FILE_ADDRESS_PREFIX}absolute/{}{}",
        if unc { "/" } else { "" },
        encode_path(absolute)
    )
}

/// Read a file address back into its parts without resolving `.` or `..`.
/// Query and fragment suffixes are ignored; encoded path segments are decoded.
pub fn parse_file_address(address: &str) -> Option<FileAddress> {
    if !address.starts_with(FILE_ADDRESS_PREFIX) {
        return None;
    }
    let body = &address[FILE_ADDRESS_PREFIX.len()..];
    let end = body.find(['?', '#']).unwrap_or(body.len());
    let mut parts = body[..end].split('/');
    let scope = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    match scope {
        "session" => {
            let (id, segments) = rest.split_first()?;
            if id.is_empty() || segments.is_empty() {
                return None;
            }
            let session_id = decode_segment(id)?;
            let mut decoded = Vec::with_capacity(segments.len());
            for segment in segments {
                decoded.push(decode_segment(segment)?);
            }
            Some(FileAddress::Session {
                session_id,
                path: decoded.join("/"),
            })
        }
        "absolute" => {
            // An empty first segment with more behind it is a UNC path's `//`.
            let unc = rest.first() == Some(&"") && rest.len() > 1;
            let segments: Vec<&str> = if unc { rest[1..].to_vec() } else { rest };
            if segments.is_empty() || segments[0].is_empty() {
                return None;
            }
            let mut decoded = Vec::with_capacity(segments.len());
            for segment in &segments {
                decoded.push(decode_segment(segment)?);
            }
            if unc {
                return Some(FileAddress::Absolute {
                    path: format!("//{}", decoded.join("/")),
                });
            }
            Some(FileAddress::Absolute {
                path: if is_drive_segment(decoded.first().map(String::as_str)) {
                    decoded.join("/")
                } else {
                    format!("/{}", decoded.join("/"))
                },
            })
        }
        _ => None,
    }
}

/// The address of a file as a caller holds its path: carries the absolute path
/// whenever one is known, so it names the same file after the Session's
/// directory moves.
pub fn file_address_for(session_id: &str, cwd: Option<&str>, path: &str) -> String {
    session_file_address(session_id, &resolve_workspace_path(cwd, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_absolute_paths() {
        assert!(is_absolute_workspace_path("/a/b"));
        assert!(is_absolute_workspace_path("C:/x"));
        assert!(is_absolute_workspace_path("C:\\x"));
        assert!(is_absolute_workspace_path("\\\\server\\share"));
        assert!(!is_absolute_workspace_path("rel/path"));
        assert!(!is_absolute_workspace_path("./rel"));
    }

    #[test]
    fn resolves_workspace_relative_paths() {
        assert_eq!(
            resolve_workspace_path(Some("/ws"), "src/a.ts"),
            "/ws/src/a.ts"
        );
        assert_eq!(
            resolve_workspace_path(Some("/ws/"), "./src/a.ts"),
            "/ws/src/a.ts"
        );
        assert_eq!(resolve_workspace_path(None, "src/a.ts"), "src/a.ts");
        assert_eq!(resolve_workspace_path(Some("/ws"), "/abs/x"), "/abs/x");
        assert_eq!(
            resolve_workspace_path(Some("C:\\ws"), "src\\a.ts"),
            "C:\\ws\\src\\a.ts"
        );
    }

    #[test]
    fn abbreviates_posix_home() {
        assert_eq!(abbreviate_home_path("/home/ys/x", Some("/home/ys")), "~/x");
        assert_eq!(abbreviate_home_path("/home/ys", Some("/home/ys")), "~");
        assert_eq!(abbreviate_home_path("/other", Some("/home/ys")), "/other");
        assert_eq!(abbreviate_home_path("/home/ys", None), "/home/ys");
    }

    #[test]
    fn splits_path_parts() {
        let parts = path_parts_of("/a/b/c.txt");
        assert_eq!(parts.directory, "/a/b/");
        assert_eq!(parts.name, "c.txt");
        let dir = path_parts_of("/a/b/");
        assert_eq!(dir.name, "b");
        assert_eq!(path_parts_of("\\\\srv\\sh\\f").name, "f");
        assert_eq!(workspace_title_of("/a/b/c"), "c");
    }

    #[test]
    fn relativizes_to_cwd() {
        assert_eq!(relativize_to_cwd("/ws/a/b", Some("/ws")), "a/b");
        assert_eq!(relativize_to_cwd("/other/x", Some("/ws")), "/other/x");
        assert_eq!(relativize_to_cwd("C:\\ws\\a", Some("C:\\ws")), "a");
    }

    #[test]
    fn file_addresses_round_trip() {
        let address = session_file_address("s-1", "/ws/a file/x.txt");
        assert_eq!(
            parse_file_address(&address),
            Some(FileAddress::Session {
                session_id: "s-1".into(),
                path: "/ws/a file/x.txt".into()
            })
        );
        let absolute = absolute_file_address("/home/ys/notes.txt");
        assert_eq!(absolute, "dsh-resource://file/absolute/home/ys/notes.txt");
        assert_eq!(
            parse_file_address(&absolute),
            Some(FileAddress::Absolute {
                path: "/home/ys/notes.txt".into()
            })
        );
        let drive = absolute_file_address("C:\\x\\y.txt");
        assert_eq!(
            parse_file_address(&drive),
            Some(FileAddress::Absolute {
                path: "C:/x/y.txt".into()
            })
        );
        let unc = absolute_file_address("\\\\server\\share\\x.txt");
        assert_eq!(
            parse_file_address(&unc),
            Some(FileAddress::Absolute {
                path: "//server/share/x.txt".into()
            })
        );
    }

    #[test]
    fn rejects_non_addresses() {
        assert_eq!(parse_file_address("https://x"), None);
        assert_eq!(parse_file_address("dsh-resource://file/session//"), None);
        // Malformed percent escape is no address.
        assert_eq!(parse_file_address("dsh-resource://file/absolute/%zz"), None);
    }

    #[test]
    fn file_media_url_rules() {
        assert_eq!(
            file_media_url("https://app.example.com/", "/a/b.txt"),
            Some("https://app.example.com/api/file?path=%2Fa%2Fb.txt".to_string())
        );
        assert_eq!(file_media_url("ftp://x/", "/a"), None);
        assert_eq!(file_media_url("https://x/", "relative"), None);
        assert_eq!(file_media_url("https://x/", "//server/x"), None);
    }
}
