//! Workspace-path and file-resource address logic.
//!
//! This is the native, browser-free port of the exact grammar owned by
//! `@deepseek-ai/dsh-util-workspace-path`. It stays local to this migration
//! unit because the workspace-path lane is independently owned; integrators may
//! replace these functions with that lane's crate without changing callers.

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

/// Split a path into its directory prefix and final segment using both `/` and `\`.
pub fn path_parts_of(path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return (String::new(), path.to_owned());
    }
    let cut = trimmed
        .rfind(['/', '\\'])
        .map_or(0, |position| position + 1);
    (trimmed[..cut].to_owned(), trimmed[cut..].to_owned())
}

fn encode_percent(byte: u8) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(3);
    out.push('%');
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 0xf) as usize] as char);
    out
}

/// JavaScript `encodeURIComponent`, including its exact unreserved set.
pub fn encode_uri_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        let c = *byte as char;
        let unreserved = c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')');
        if unreserved {
            out.push(c);
        } else {
            out.push_str(&encode_percent(*byte));
        }
    }
    out
}

/// JavaScript `decodeURIComponent`: malformed percent sequences and invalid
/// UTF-8 are errors, not lossy text.
pub fn decode_uri_component(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 2 >= bytes.len() {
            return Err(());
        }
        let hex = |byte: u8| -> Result<u8, ()> {
            match byte {
                b'0'..=b'9' => Ok(byte - b'0'),
                b'a'..=b'f' => Ok(byte - b'a' + 10),
                b'A'..=b'F' => Ok(byte - b'A' + 10),
                _ => Err(()),
            }
        };
        decoded.push(hex(bytes[index + 1])? * 16 + hex(bytes[index + 2])?);
        index += 3;
    }
    String::from_utf8(decoded).map_err(|_| ())
}

fn encode_segment(segment: &str) -> String {
    encode_uri_component(segment).replace("%3A", ":")
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub const FILE_ADDRESS_PREFIX: &str = "dsh-resource://file/";

/// A parsed file resource address.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileAddress {
    Session { session_id: String, path: String },
    Absolute { path: String },
}

/// Build the address of a file read through one Session.
pub fn session_file_address(session_id: &str, path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    format!(
        "{FILE_ADDRESS_PREFIX}session/{}/{}",
        encode_segment(session_id),
        encode_path(normalized)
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
    let rest = address.strip_prefix(FILE_ADDRESS_PREFIX)?;
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let mut parts = rest[..end].split('/');
    let scope = parts.next()?;
    match scope {
        "session" => {
            let id = parts.next()?;
            if id.is_empty() {
                return None;
            }
            let segments: Vec<&str> = parts.collect();
            if segments.is_empty() {
                return None;
            }
            let session_id = decode_uri_component(id).ok()?;
            let mut path = String::new();
            for (index, segment) in segments.iter().enumerate() {
                if index != 0 {
                    path.push('/');
                }
                path.push_str(&decode_uri_component(segment).ok()?);
            }
            Some(FileAddress::Session { session_id, path })
        }
        "absolute" => {
            let raw: Vec<&str> = parts.collect();
            let unc = raw.first() == Some(&"") && raw.len() > 1;
            let segments = if unc { &raw[1..] } else { &raw[..] };
            if segments.is_empty() || segments[0].is_empty() {
                return None;
            }
            let mut decoded = Vec::with_capacity(segments.len());
            for segment in segments {
                decoded.push(decode_uri_component(segment).ok()?);
            }
            let joined = decoded.join("/");
            let first = decoded.first()?;
            let drive = first.len() == 2
                && first.as_bytes()[0].is_ascii_alphabetic()
                && first.as_bytes()[1] == b':';
            let path = if unc {
                format!("//{joined}")
            } else if drive {
                joined
            } else {
                format!("/{joined}")
            };
            Some(FileAddress::Absolute { path })
        }
        _ => None,
    }
}

/// The session and path one session-scoped file address names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionFile {
    pub session_id: String,
    pub path: String,
}

/// Exact `hostFileOf` behavior: non-session addresses are programming errors.
pub fn host_file_of(address: &str) -> Result<SessionFile, String> {
    match parse_file_address(address) {
        Some(FileAddress::Session { session_id, path }) => Ok(SessionFile { session_id, path }),
        _ => Err(format!(
            "ui-sidebar-documentpreview: not a session file address \"{address}\""
        )),
    }
}

fn url_join_file_route(base: &str) -> Option<String> {
    if !(base.starts_with("http://")
        || base.starts_with("https://")
        || base.starts_with("dsh-app://app/"))
    {
        return None;
    }
    let without_query = base.split(['?', '#']).next()?;
    let prefix = if without_query.ends_with('/') {
        without_query.to_owned()
    } else {
        match without_query.rfind('/') {
            // Keep the scheme and authority; a filename in the final segment is replaced.
            Some(index) if index > without_query.find("://").map_or(0, |p| p + 2) => {
                without_query[..index + 1].to_owned()
            }
            _ => format!("{without_query}/"),
        }
    };
    Some(format!("{prefix}api/file"))
}

/// Address a decoded absolute file path through the authenticated file route.
pub fn file_media_url(base: &str, path: &str) -> Option<String> {
    if !is_absolute_workspace_path(path)
        || path.starts_with("//")
        || path.starts_with("\\\\")
        || path.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}')
    {
        return None;
    }
    let route = url_join_file_route(base)?;
    Some(format!("{route}?path={}", encode_uri_component(path)))
}

/// The tab title for one `file:` address: its decoded basename.
pub fn basename_of(address: &str) -> String {
    let name = &address[address.rfind('/').map_or(0, |index| index + 1)..];
    if name.is_empty() {
        return address.to_owned();
    }
    decode_uri_component(name).unwrap_or_else(|_| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_addresses_round_trip_once() {
        let address = session_file_address("s/1", "../a b#c?.txt");
        assert_eq!(
            parse_file_address(&format!("{address}?ignored=1#section")),
            Some(FileAddress::Session {
                session_id: "s/1".into(),
                path: "../a b#c?.txt".into(),
            })
        );
        assert_eq!(
            parse_file_address("dsh-resource://file/absolute/C:/w/notes.md"),
            Some(FileAddress::Absolute {
                path: "C:/w/notes.md".into()
            })
        );
        assert_eq!(
            parse_file_address("dsh-resource://file/absolute//server/share/x.txt"),
            Some(FileAddress::Absolute {
                path: "//server/share/x.txt".into()
            })
        );
    }

    #[test]
    fn invalid_file_addresses_are_rejected() {
        for address in [
            "dsh-resource://file/session",
            "dsh-resource://file/session//../a.md",
            "dsh-resource://file/session/s-1",
            "dsh-resource://file/session/%/../a.md",
            "dsh-resource://file/session/s-1/../%ZZ.md",
            "DSH-RESOURCE://file/session/s-1/../a.md",
            "dsh-resource://File/session/s-1/../a.md",
        ] {
            assert_eq!(parse_file_address(address), None, "{address}");
        }
    }

    #[test]
    fn basename_matches_decode_uri_component_contract() {
        assert_eq!(
            basename_of("dsh-resource://file/session/s-1/work/notes/a%20b%23c.md"),
            "a b#c.md"
        );
        assert_eq!(
            basename_of("dsh-resource://file/session/s-1/"),
            "dsh-resource://file/session/s-1/"
        );
        assert_eq!(
            basename_of("dsh-resource://file/session/s-1/work/%E0%A4%A"),
            "%E0%A4%A"
        );
    }

    #[test]
    fn file_media_url_preserves_deployment_prefix() {
        assert_eq!(
            file_media_url("https://example.test/tools/dsh/index.html", "/work/a.png"),
            Some("https://example.test/tools/dsh/api/file?path=%2Fwork%2Fa.png".into())
        );
        assert_eq!(
            file_media_url("dsh-app://app/", "/work/图 片.png"),
            Some("dsh-app://app/api/file?path=%2Fwork%2F%E5%9B%BE%20%E7%89%87.png".into())
        );
        assert_eq!(file_media_url("ws://localhost/", "/work/a.png"), None);
        assert_eq!(
            file_media_url("https://example.test/", "relative/a.png"),
            None
        );
    }
}
