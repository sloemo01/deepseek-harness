//! Exact POSIX `node:path` algorithms used by the worker compatibility layer.
//!
//! This is a byte-for-byte transliteration of the TypeScript port, which is in
//! turn transliterated from Node. It is deliberately lexical: unlike the VFS's
//! normalizing helper, `dirname('/a/b/..')` remains `/a/b`, matching Node.

const CHAR_DOT: u8 = b'.';
const CHAR_FORWARD_SLASH: u8 = b'/';
const CHAR_BACKWARD_SLASH: u8 = b'\\';
const CHAR_COLON: u8 = b':';

/// Parsed path object returned by [`parse`].
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ParsedPath {
    pub root: String,
    pub dir: String,
    pub base: String,
    pub ext: String,
    pub name: String,
}

fn cwd_slot() -> &'static std::sync::RwLock<String> {
    static SLOT: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::RwLock::new("/dsh".into()))
}

/// Install the process shim's working directory for relative path resolution.
/// The process lane owns updating this; `path.resolve` must never leak the
/// host kernel cwd into the worker's virtual filesystem.
pub fn install_process_cwd(cwd: impl Into<String>) {
    *cwd_slot().write().expect("worker path cwd poisoned") = cwd.into();
}

fn cwd() -> String {
    cwd_slot().read().expect("worker path cwd poisoned").clone()
}

fn byte_at(text: &str, index: usize) -> u8 {
    text.as_bytes()[index]
}

fn validate_path(path: &str) {
    // Rust's `&str` already proves stringness at the type boundary. This
    // function exists to keep the port structurally aligned with Node's.
    let _ = path;
}

/// Rust's string type already performs Node's `assertPath` type boundary; the
/// function remains as the oracle's explicit validation point.
pub fn assert_path(path: &str) {
    validate_path(path);
}

/// Resolve `.` and `..` segments; `allow_above_root` keeps leading `..` for
/// relative inputs.
pub fn normalize_string(path: &str, allow_above_root: bool) -> String {
    let bytes = path.as_bytes();
    let mut res = String::new();
    let mut last_segment_length = 0usize;
    let mut last_slash: isize = -1;
    let mut dots = 0i32;
    let mut code = 0u8;
    let mut i = 0usize;
    while i <= bytes.len() {
        if i < bytes.len() {
            code = bytes[i];
        } else if code == CHAR_FORWARD_SLASH {
            break;
        } else {
            code = CHAR_FORWARD_SLASH;
        }
        if code == CHAR_FORWARD_SLASH {
            if last_slash == i as isize - 1 || dots == 1 {
                // Empty segment or `.`.
            } else if dots == 2 {
                let res_bytes = res.as_bytes();
                if res_bytes.len() < 2
                    || last_segment_length != 2
                    || res_bytes[res_bytes.len() - 1] != CHAR_DOT
                    || res_bytes[res_bytes.len() - 2] != CHAR_DOT
                {
                    if res_bytes.len() > 2 {
                        match res.rfind('/') {
                            None => {
                                res.clear();
                                last_segment_length = 0;
                            }
                            Some(last_slash_index) => {
                                res.truncate(last_slash_index);
                                last_segment_length = match res.rfind('/') {
                                    None => res.len(),
                                    Some(index) => res.len() - 1 - index,
                                };
                            }
                        }
                        last_slash = i as isize;
                        dots = 0;
                        i += 1;
                        continue;
                    } else if !res.is_empty() {
                        res.clear();
                        last_segment_length = 0;
                        last_slash = i as isize;
                        dots = 0;
                        i += 1;
                        continue;
                    }
                }
                if allow_above_root {
                    if res.is_empty() {
                        res.push_str("..");
                    } else {
                        res.push_str("/..");
                    }
                    last_segment_length = 2;
                }
            } else {
                let start = (last_slash + 1) as usize;
                let segment = &path[start..i];
                if res.is_empty() {
                    res.push_str(segment);
                } else {
                    res.push('/');
                    res.push_str(segment);
                }
                last_segment_length = i - start;
            }
            last_slash = i as isize;
            dots = 0;
        } else if code == CHAR_DOT && dots != -1 {
            dots += 1;
        } else {
            dots = -1;
        }
        i += 1;
    }
    res
}

/// Resolve a sequence of paths into an absolute normalized path.
pub fn resolve(paths: &[&str]) -> String {
    let mut resolved = String::new();
    let mut absolute = false;
    for index in (0..paths.len()).rev() {
        let path = paths[index];
        validate_path(path);
        if path.is_empty() {
            continue;
        }
        resolved = if resolved.is_empty() {
            path.to_owned()
        } else {
            format!("{path}/{resolved}")
        };
        absolute = byte_at(path, 0) == CHAR_FORWARD_SLASH;
        if absolute {
            break;
        }
    }
    if !absolute {
        let base = cwd();
        resolved = if resolved.is_empty() {
            base.clone()
        } else {
            format!("{base}/{resolved}")
        };
        absolute = byte_at(&base, 0) == CHAR_FORWARD_SLASH;
    }
    let normalized = normalize_string(&resolved, !absolute);
    if absolute {
        return format!("/{normalized}");
    }
    if normalized.is_empty() {
        ".".into()
    } else {
        normalized
    }
}

/// Normalize a path, resolving `.`, `..`, and duplicate separators.
pub fn normalize(path: &str) -> String {
    validate_path(path);
    if path.is_empty() {
        return ".".into();
    }
    let is_absolute_path = byte_at(path, 0) == CHAR_FORWARD_SLASH;
    let trailing_separator = byte_at(path, path.len() - 1) == CHAR_FORWARD_SLASH;
    let mut normalized = normalize_string(path, !is_absolute_path);
    if normalized.is_empty() {
        if is_absolute_path {
            return "/".into();
        }
        return if trailing_separator {
            "./".into()
        } else {
            ".".into()
        };
    }
    if trailing_separator {
        normalized.push('/');
    }
    if is_absolute_path {
        format!("/{normalized}")
    } else {
        normalized
    }
}

pub fn is_absolute(path: &str) -> bool {
    validate_path(path);
    !path.is_empty() && byte_at(path, 0) == CHAR_FORWARD_SLASH
}

/// Join path segments with `/`, then normalize.
pub fn join(paths: &[&str]) -> String {
    if paths.is_empty() {
        return ".".into();
    }
    let mut joined: Option<String> = None;
    for path in paths {
        validate_path(path);
        if path.is_empty() {
            continue;
        }
        joined = Some(match joined {
            None => (*path).to_owned(),
            Some(previous) => format!("{previous}/{path}"),
        });
    }
    joined.map_or_else(|| ".".into(), |value| normalize(&value))
}

/// Relative path from one location to another; empty when both resolve identically.
pub fn relative(from: &str, to: &str) -> String {
    validate_path(from);
    validate_path(to);
    if from == to {
        return String::new();
    }
    let from_resolved = resolve(&[from]);
    let to_resolved = resolve(&[to]);
    if from_resolved == to_resolved {
        return String::new();
    }
    let from_parts: Vec<&str> = from_resolved
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let to_parts: Vec<&str> = to_resolved
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let mut shared = 0usize;
    while shared < from_parts.len()
        && shared < to_parts.len()
        && from_parts[shared] == to_parts[shared]
    {
        shared += 1;
    }
    let mut parts = vec![".."; from_parts.len() - shared];
    parts.extend(&to_parts[shared..]);
    parts.join("/")
}

/// Lexical directory portion, exactly as Node defines it (no normalization).
pub fn dirname(path: &str) -> String {
    validate_path(path);
    if path.is_empty() {
        return ".".into();
    }
    let has_root = byte_at(path, 0) == CHAR_FORWARD_SLASH;
    let mut end: isize = -1;
    let mut matched_slash = true;
    for i in (1..path.len()).rev() {
        if byte_at(path, i) == CHAR_FORWARD_SLASH {
            if !matched_slash {
                end = i as isize;
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    if end == -1 {
        return if has_root { "/".into() } else { ".".into() };
    }
    if has_root && end == 1 {
        return "//".into();
    }
    path[..end as usize].into()
}

/// Lexical last portion, optionally stripping `suffix`.
pub fn basename(path: &str, suffix: Option<&str>) -> String {
    validate_path(path);
    let bytes = path.as_bytes();
    let mut start = 0usize;
    let mut end: isize = -1;
    let mut matched_slash = true;
    if let Some(suffix) = suffix.filter(|suffix| !suffix.is_empty() && suffix.len() <= path.len()) {
        if suffix == path {
            return String::new();
        }
        let suffix_bytes = suffix.as_bytes();
        let mut ext_idx = suffix_bytes.len() as isize - 1;
        let mut first_non_slash_end: isize = -1;
        for i in (0..bytes.len()).rev() {
            let code = bytes[i];
            if code == CHAR_FORWARD_SLASH {
                if !matched_slash {
                    start = i + 1;
                    break;
                }
                continue;
            }
            if first_non_slash_end == -1 {
                matched_slash = false;
                first_non_slash_end = i as isize + 1;
            }
            if ext_idx >= 0 {
                if code == suffix_bytes[ext_idx as usize] {
                    ext_idx -= 1;
                    if ext_idx == -1 {
                        end = i as isize;
                    }
                } else {
                    ext_idx = -1;
                    end = first_non_slash_end;
                }
            }
        }
        if start as isize == end {
            end = first_non_slash_end;
        } else if end == -1 {
            end = path.len() as isize;
        }
        return path[start..end as usize].into();
    }
    for i in (0..bytes.len()).rev() {
        if bytes[i] == CHAR_FORWARD_SLASH {
            if !matched_slash {
                start = i + 1;
                break;
            }
        } else if end == -1 {
            matched_slash = false;
            end = i as isize + 1;
        }
    }
    if end == -1 {
        String::new()
    } else {
        path[start..end as usize].into()
    }
}

/// Extension of the last path segment, including the leading dot.
pub fn extname(path: &str) -> String {
    validate_path(path);
    let bytes = path.as_bytes();
    let mut start_dot: isize = -1;
    let mut start_part = 0usize;
    let mut end: isize = -1;
    let mut matched_slash = true;
    let mut pre_dot_state = 0i32;
    for i in (0..bytes.len()).rev() {
        let code = bytes[i];
        if code == CHAR_FORWARD_SLASH {
            if !matched_slash {
                start_part = i + 1;
                break;
            }
            continue;
        }
        if end == -1 {
            matched_slash = false;
            end = i as isize + 1;
        }
        if code == CHAR_DOT {
            if start_dot == -1 {
                start_dot = i as isize;
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot != -1 {
            pre_dot_state = -1;
        }
    }
    if start_dot == -1
        || end == -1
        || pre_dot_state == 0
        || (pre_dot_state == 1 && start_dot == end - 1 && start_dot == start_part as isize + 1)
    {
        return String::new();
    }
    path[start_dot as usize..end as usize].into()
}

/// Nullable/format input matching Node's `path.format` object. `None` is the
/// JavaScript absent/null case; `Some("")` is an explicitly empty field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedPathInput {
    pub root: Option<String>,
    pub dir: Option<String>,
    pub base: Option<String>,
    pub ext: Option<String>,
    pub name: Option<String>,
}

/// Build a path from independent parsed parts using Node's nullish fallback.
pub fn format_object(path_object: &ParsedPathInput) -> String {
    let dir = path_object
        .dir
        .as_deref()
        .or(path_object.root.as_deref())
        .unwrap_or("");
    let base = path_object.base.clone().unwrap_or_else(|| {
        format!(
            "{}{}",
            path_object.name.as_deref().unwrap_or(""),
            path_object.ext.as_deref().unwrap_or("")
        )
    });
    if dir.is_empty() {
        return base;
    }
    if Some(dir) == path_object.root.as_deref() {
        format!("{dir}{base}")
    } else {
        format!("{dir}/{base}")
    }
}

/// Build a path from a complete parsed value.
pub fn format(path_object: &ParsedPath) -> String {
    format_object(&ParsedPathInput {
        root: Some(path_object.root.clone()),
        dir: Some(path_object.dir.clone()),
        base: Some(path_object.base.clone()),
        ext: Some(path_object.ext.clone()),
        name: Some(path_object.name.clone()),
    })
}

/// Split a path into root/dir/base/ext/name lexically, as in Node.
pub fn parse(path: &str) -> ParsedPath {
    validate_path(path);
    let base = basename(path, None);
    let ext = extname(path);
    let trimmed = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    let last_slash = trimmed.rfind('/').map(|index| index as isize).unwrap_or(-1);
    let root = if is_absolute(path) { "/" } else { "" }.to_owned();
    let dir = if trimmed.is_empty() {
        root.clone()
    } else if last_slash == -1 {
        String::new()
    } else if last_slash == 0 {
        "/".into()
    } else {
        trimmed[..last_slash as usize].into()
    };
    ParsedPath {
        root,
        dir,
        base: base.clone(),
        ext: ext.clone(),
        name: if ext.is_empty() {
            base
        } else {
            base[..base.len() - ext.len()].into()
        },
    }
}

pub const SEP: &str = "/";
pub const DELIMITER: &str = ":";

/// Windows namespace prefixes do not exist in the worker's Linux-facing VFS.
pub fn to_namespaced_path(path: &str) -> String {
    path.into()
}

pub fn is_win32_separator(code: u8) -> bool {
    code == CHAR_FORWARD_SLASH || code == CHAR_BACKWARD_SLASH
}

pub fn is_windows_device_root(code: u8) -> bool {
    code.is_ascii_uppercase() || code.is_ascii_lowercase()
}

/// Node's `path.win32.isAbsolute`; this is the only win32 member cross-platform
/// callers legitimately use in the oracle.
pub fn win32_is_absolute(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let bytes = path.as_bytes();
    is_win32_separator(bytes[0])
        || (path.len() > 2
            && is_windows_device_root(bytes[0])
            && bytes[1] == CHAR_COLON
            && is_win32_separator(bytes[2]))
}

/// Error text used by every other `win32` member in the oracle.
pub fn win32_unreachable(member: &str) -> String {
    format!(
        "web-preview: node:path.win32.{member} is unreachable — the worker host reports platform \"linux\""
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_posix_diff_representative_cases() {
        // Values are Node posix answers for the differential corpus in the oracle.
        assert_eq!(normalize(""), ".");
        assert_eq!(normalize("//"), "/");
        assert_eq!(normalize("a//b"), "a/b");
        assert_eq!(normalize("/a/../.."), "/");
        assert_eq!(normalize("../../a//"), "../../a/");
        assert_eq!(dirname("/a/b/.."), "/a/b");
        assert_eq!(dirname("//a"), "//");
        assert_eq!(basename("/a/b/..", None), "..");
        assert_eq!(basename("c.txt", Some(".txt")), "c");
        assert_eq!(basename(".txt", Some(".txt")), "");
        assert_eq!(extname("a/b."), ".");
        assert_eq!(extname("a/.txt"), "");
        assert_eq!(join(&["a/", "/b"]), "a/b");
        assert_eq!(relative("/a/b", "/a/b/c"), "c");
        assert_eq!(relative("/a/b/c", "/a/b"), "..");
        let parsed = parse("/a/b/c.txt");
        assert_eq!(parsed.root, "/");
        assert_eq!(parsed.dir, "/a/b");
        assert_eq!(parsed.base, "c.txt");
        assert_eq!(parsed.ext, ".txt");
        assert_eq!(parsed.name, "c");
    }

    #[test]
    fn win32_absolute_matches_node_cases() {
        for (path, expected) in [
            ("", false),
            ("C:", false),
            ("C:\\x", true),
            ("c:/x", true),
            ("C:x", false),
            ("\\x", true),
            ("/x", true),
            ("\\\\server\\share", true),
            ("x\\y", false),
            ("1:\\x", false),
        ] {
            assert_eq!(win32_is_absolute(path), expected, "{path}");
        }
    }
    #[test]
    fn resolve_uses_worker_process_cwd_not_host_cwd() {
        install_process_cwd("/dsh/workspace");
        assert_eq!(resolve(&["notes.txt"]), "/dsh/workspace/notes.txt");
        assert_eq!(relative("/dsh/workspace", "/dsh/workspace/a/b"), "a/b");
        install_process_cwd("/dsh");
    }
}
