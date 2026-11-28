//! Browser-safe Workspace path, display, resource-address, and media URL helpers.

/// Whether a path uses a Windows drive or UNC prefix.
fn is_windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}

/// Whether a path is absolute in either spelling the Host accepts.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || is_windows_style_path(path)
}

/// Resolve a Workspace-relative path into the Host-facing spelling used by path operations.
pub fn resolve_workspace_path(cwd: Option<&str>, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        return path.to_string();
    }
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_string();
    };
    let separator = if is_windows_style_path(cwd) && cwd.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let base = cwd.trim_end_matches(['/', '\\']);
    let mut relative = path;
    loop {
        if let Some(rest) = relative
            .strip_prefix("./")
            .or_else(|| relative.strip_prefix(".\\"))
        {
            relative = rest;
        } else if let Some(rest) = relative
            .strip_prefix('/')
            .or_else(|| relative.strip_prefix('\\'))
        {
            relative = rest;
        } else {
            break;
        }
    }
    format!("{base}{separator}{relative}")
}

/// Abbreviate a POSIX home directory for display.
pub fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path.to_string();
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
    if let Some(rest) = path.strip_prefix(&format!("{root}/")) {
        return format!("~/{rest}");
    }
    path.to_string()
}

/// Read the final non-empty segment of a Workspace path for display.
pub fn workspace_title_of(path: &str) -> String {
    path_parts_of(path).name
}

/// Split a path for display into its directory prefix and final segment.
pub fn path_parts_of(path: &str) -> PathParts {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return PathParts {
            directory: String::new(),
            name: path.to_string(),
        };
    }
    let cut = trimmed.rfind(['/', '\\']).map_or(0, |index| index + 1);
    PathParts {
        directory: trimmed[..cut].to_string(),
        name: trimmed[cut..].to_string(),
    }
}

/// Display path split result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathParts {
    pub directory: String,
    pub name: String,
}

/// A file resource address in session or absolute scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileAddress {
    Session {
        /// The Session whose Host workspace resolves the path.
        session_id: String,
        /// Absolute or workspace-relative `/`-separated path.
        path: String,
    },
    Absolute {
        /// Absolute `/`-separated path.
        path: String,
    },
}

/// The scheme and type every file address opens with.
pub const FILE_ADDRESS_PREFIX: &str = "dsh-resource://file/";

fn hex(byte: u8) -> char {
    match byte {
        0..=9 => (b'0' + byte) as char,
        _ => (b'A' + byte - 10) as char,
    }
}

fn encode_uri_component(segment: &str) -> String {
    let mut out = String::new();
    for byte in segment.as_bytes() {
        let c = *byte as char;
        if c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            out.push(c);
        } else {
            out.push('%');
            out.push(hex(byte >> 4));
            out.push(hex(byte & 0x0f));
        }
    }
    out
}

fn decode_uri_component(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            out.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 2 >= bytes.len() {
            return None;
        }
        let value = |byte: u8| -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            }
        };
        let high = value(bytes[index + 1])?;
        let low = value(bytes[index + 2])?;
        out.push((high << 4) | low);
        index += 3;
    }
    String::from_utf8(out).ok()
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

fn is_drive_segment(segment: Option<&String>) -> bool {
    segment.is_some_and(|segment| {
        segment.len() == 2
            && segment.as_bytes()[0].is_ascii_alphabetic()
            && segment.as_bytes()[1] == b':'
    })
}

/// Build the address of a file read through one Session.
pub fn session_file_address(session_id: &str, path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_string();
    }
    format!(
        "{FILE_ADDRESS_PREFIX}session/{}/{}",
        encode_segment(session_id),
        encode_path(&normalized)
    )
}

/// Build the address of a file by its absolute path.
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
pub fn parse_file_address(address: &str) -> Option<FileAddress> {
    if !address.starts_with(FILE_ADDRESS_PREFIX) {
        return None;
    }
    let rest_all = &address[FILE_ADDRESS_PREFIX.len()..];
    let end = rest_all.find(['?', '#']).unwrap_or(rest_all.len());
    let parts: Vec<String> = rest_all[..end].split('/').map(str::to_string).collect();
    match parts.first()?.as_str() {
        "session" => {
            let id = parts.get(1)?;
            if id.is_empty() || parts.len() < 3 {
                return None;
            }
            let session_id = decode_uri_component(id)?;
            let mut path = String::new();
            for segment in &parts[2..] {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(&decode_uri_component(segment)?);
            }
            Some(FileAddress::Session { session_id, path })
        }
        "absolute" => {
            let rest = &parts[1..];
            let unc = rest.first().is_some_and(String::is_empty) && rest.len() > 1;
            let encoded = if unc { &rest[1..] } else { rest };
            if encoded.is_empty() {
                return None;
            }
            let mut segments = Vec::with_capacity(encoded.len());
            for segment in encoded {
                segments.push(decode_uri_component(segment)?);
            }
            if segments.first().is_none_or(String::is_empty) {
                return None;
            }
            if unc {
                return Some(FileAddress::Absolute {
                    path: format!("//{}", segments.join("/")),
                });
            }
            let joined = segments.join("/");
            let path = if is_drive_segment(segments.first()) {
                joined
            } else {
                format!("/{joined}")
            };
            Some(FileAddress::Absolute { path })
        }
        _ => None,
    }
}

/// The address of a file as a caller holds its path.
pub fn file_address_for(session_id: &str, cwd: Option<&str>, path: &str) -> String {
    session_file_address(session_id, &resolve_workspace_path(cwd, path))
}

/// Strip the workspace root from a workspace-rooted absolute path (display only).
pub fn relativize_to_cwd(text: &str, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return text.to_string();
    };
    let root = cwd.trim_end_matches(['/', '\\']);
    if let Some(rest) = text.strip_prefix(&format!("{root}/")) {
        return rest.to_string();
    }
    if let Some(rest) = text.strip_prefix(&format!("{root}\\")) {
        return rest.to_string();
    }
    text.to_string()
}

fn encode_query_component(text: &str) -> String {
    encode_uri_component(text)
}

/// Resolve a relative reference against a base URL with `new URL(rel, base)`
/// path semantics: a trailing-slash base appends, otherwise the final segment
/// is replaced; a bare authority resolves at the root.
fn join_url(base: &str, relative: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{relative}")
    } else if let Some(scheme) = base.find("://") {
        let after_scheme = scheme + 3;
        match base[after_scheme..].rfind('/') {
            Some(slash) => format!("{}{relative}", &base[..after_scheme + slash + 1]),
            None => format!("{base}/{relative}"),
        }
    } else {
        format!("{base}/{relative}")
    }
}

/// Address a decoded absolute file path through the authenticated file route.
pub fn file_media_url(base: &str, path: &str) -> Option<String> {
    let http = base.starts_with("http:") || base.starts_with("https:");
    let app = base.starts_with("dsh-app://app/");
    let network_share = path.len() >= 2 && path[..2].bytes().all(|b| matches!(b, b'/' | b'\\'));
    if (!http && !app)
        || !is_absolute_workspace_path(path)
        || network_share
        || path
            .chars()
            .any(|c| (c as u32) <= 0x1f || (c as u32) == 0x7f)
    {
        return None;
    }
    Some(join_url(
        base,
        &format!("api/file?path={}", encode_query_component(path)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_abbreviates_paths() {
        assert_eq!(
            resolve_workspace_path(Some("/work"), "./src/a.rs"),
            "/work/src/a.rs"
        );
        assert_eq!(
            resolve_workspace_path(Some("C:\\repo"), "src\\a.rs"),
            "C:\\repo\\src\\a.rs"
        );
        assert_eq!(resolve_workspace_path(None, "src"), "src");
        assert_eq!(abbreviate_home_path("/home/u/x", Some("/home/u")), "~/x");
        assert_eq!(abbreviate_home_path("/home/u", Some("/home/u")), "~");
    }

    #[test]
    fn display_parts_match_separator_behavior() {
        assert_eq!(workspace_title_of("/a/b/"), "b");
        assert_eq!(workspace_title_of("C:\\x\\y\\"), "y");
        assert_eq!(
            path_parts_of("a/b.txt"),
            PathParts {
                directory: "a/".into(),
                name: "b.txt".into()
            }
        );
        assert_eq!(
            path_parts_of("///"),
            PathParts {
                directory: "".into(),
                name: "///".into()
            }
        );
    }

    #[test]
    fn file_addresses_round_trip_segments() {
        let address = session_file_address("s 1", "./dir/a#b.txt");
        assert_eq!(address, "dsh-resource://file/session/s%201/dir/a%23b.txt");
        assert_eq!(
            parse_file_address(&address),
            Some(FileAddress::Session {
                session_id: "s 1".into(),
                path: "dir/a#b.txt".into()
            })
        );
        let absolute = absolute_file_address("/home/u/a b.txt");
        assert_eq!(
            parse_file_address(&absolute),
            Some(FileAddress::Absolute {
                path: "/home/u/a b.txt".into()
            })
        );
        let drive = absolute_file_address("C:\\x\\y.txt");
        assert_eq!(
            parse_file_address(&drive),
            Some(FileAddress::Absolute {
                path: "C:/x/y.txt".into()
            })
        );
        let unc = absolute_file_address("\\\\server\\share\\x");
        assert_eq!(
            parse_file_address(&unc),
            Some(FileAddress::Absolute {
                path: "//server/share/x".into()
            })
        );
    }

    #[test]
    fn media_urls_are_admission_controlled() {
        assert_eq!(
            file_media_url("https://host/base/", "/tmp/a b.txt").as_deref(),
            Some("https://host/base/api/file?path=%2Ftmp%2Fa%20b.txt")
        );
        assert_eq!(file_media_url("javascript:bad", "/tmp/a"), None);
        assert_eq!(file_media_url("https://host/", "relative"), None);
        assert_eq!(file_media_url("https://host/", "//share/file"), None);
        assert_eq!(file_media_url("https://host/", "/\\/mix"), None);
    }

    #[test]
    fn media_urls_resolve_like_new_url() {
        assert_eq!(
            file_media_url("https://host/base", "/tmp/a").as_deref(),
            Some("https://host/api/file?path=%2Ftmp%2Fa")
        );
        assert_eq!(
            file_media_url("https://host", "/tmp/a").as_deref(),
            Some("https://host/api/file?path=%2Ftmp%2Fa")
        );
        assert_eq!(
            file_media_url("dsh-app://app/", "/tmp/a").as_deref(),
            Some("dsh-app://app/api/file?path=%2Ftmp%2Fa")
        );
    }
}
