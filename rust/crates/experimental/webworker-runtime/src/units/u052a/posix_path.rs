//! POSIX path helpers for the worker VFS: one absolute root, no drive letters, no symlinks.

pub const SEP: char = '/';

/// Collapse `.` and `..` segments. Relative input keeps leading `..` segments.
pub fn normalize(path: &str) -> String {
    let absolute = path.starts_with(SEP);
    let trailing = path.len() > 1 && path.ends_with(SEP);
    let mut out: Vec<&str> = vec![];
    for segment in path.split(SEP) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." && out.last().is_some_and(|last| *last != "..") {
            out.pop();
            continue;
        }
        if segment == ".." && absolute {
            continue;
        }
        out.push(segment);
    }
    let body = out.join("/");
    if absolute {
        return format!(
            "/{}{}",
            body,
            if trailing && !body.is_empty() {
                "/"
            } else {
                ""
            }
        );
    }
    if body.is_empty() {
        return if trailing { "./".into() } else { ".".into() };
    }
    format!("{}{}", body, if trailing { "/" } else { "" })
}

/// Join segments and normalize the result.
pub fn join(segments: &[&str]) -> String {
    let joined = segments
        .iter()
        .filter(|segment| !segment.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        ".".into()
    } else {
        normalize(&joined)
    }
}

/// Resolve segments right-to-left against the root. The first absolute segment wins.
pub fn resolve(segments: &[&str]) -> String {
    let mut path = String::new();
    for segment in segments.iter().rev() {
        if segment.is_empty() {
            continue;
        }
        path = if path.is_empty() {
            (*segment).into()
        } else {
            format!("{segment}/{path}")
        };
        if segment.starts_with(SEP) {
            break;
        }
    }
    normalize(&if path.starts_with(SEP) {
        path
    } else {
        format!("/{path}")
    })
}

/// Directory part after normalization. This intentionally differs from Node's lexical `dirname`.
pub fn dirname(path: &str) -> String {
    let normalized = normalize(path).trim_end_matches('/').to_owned();
    match normalized.rfind(SEP) {
        None => ".".into(),
        Some(0) => "/".into(),
        Some(index) => normalized[..index].into(),
    }
}

/// Last segment after normalization, optionally stripping a suffix.
pub fn basename(path: &str, suffix: Option<&str>) -> String {
    let normalized = normalize(path).trim_end_matches('/').to_owned();
    let name = normalized.rsplit(SEP).next().unwrap_or("").to_owned();
    if let Some(suffix) = suffix {
        if suffix != name && name.ends_with(suffix) {
            return name[..name.len() - suffix.len()].into();
        }
    }
    name
}

pub fn extname(path: &str) -> String {
    let name = basename(path, None);
    match name.rfind('.') {
        Some(index) if index > 0 => name[index..].into(),
        _ => String::new(),
    }
}

pub fn is_absolute(path: &str) -> bool {
    path.starts_with(SEP)
}

pub fn relative(from: &str, to: &str) -> String {
    let source_resolved = resolve(&[from]);
    let target_resolved = resolve(&[to]);
    let source: Vec<&str> = source_resolved
        .split(SEP)
        .filter(|segment| !segment.is_empty())
        .collect();
    let target: Vec<&str> = target_resolved
        .split(SEP)
        .filter(|segment| !segment.is_empty())
        .collect();
    let mut shared = 0;
    while shared < source.len() && shared < target.len() && source[shared] == target[shared] {
        shared += 1;
    }
    let mut parts = vec![".."; source.len() - shared];
    parts.extend(&target[shared..]);
    parts.join("/")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPath {
    pub root: String,
    pub dir: String,
    pub base: String,
    pub ext: String,
    pub name: String,
}

pub fn parse(path: &str) -> ParsedPath {
    let root = if is_absolute(path) { "/" } else { "" }.to_owned();
    let base = basename(path, None);
    let ext = extname(path);
    let name = if ext.is_empty() {
        base.clone()
    } else {
        base[..base.len() - ext.len()].into()
    };
    ParsedPath {
        root,
        dir: dirname(path),
        base,
        ext,
        name,
    }
}

pub fn to_namespaced_path(path: &str) -> String {
    path.into()
}

fn percent_encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn percent_decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(format!("truncated percent escape in {text}"));
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                .map_err(|_| "invalid percent escape".to_owned())?;
            let value = u8::from_str_radix(hex, 16)
                .map_err(|_| format!("invalid percent escape %{hex}"))?;
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|error| error.to_string())
}

pub fn path_to_file_url(path: &str) -> String {
    let absolute = resolve(&[path]);
    format!(
        "file://{}",
        absolute
            .split(SEP)
            .map(percent_encode)
            .collect::<Vec<_>>()
            .join("/")
    )
}

pub fn file_url_to_path(url: &str) -> Result<String, String> {
    if !url.starts_with("file://") {
        return Err(format!("webworker vfs: not a file URL: {url}"));
    }
    let path = url["file://".len()..]
        .split(['?', '#'])
        .next()
        .unwrap_or("");
    let decoded = percent_decode(path)?;
    Ok(if decoded.is_empty() {
        "/".into()
    } else {
        decoded
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn posix_examples() {
        assert_eq!(normalize("/a/./b/../c/"), "/a/c/");
        assert_eq!(normalize("../../a//"), "../../a/");
        assert_eq!(join(&["/a", "b", "../c"]), "/a/c");
        assert_eq!(resolve(&["/a", "b", "/c", "d"]), "/c/d");
        assert_eq!(dirname("/a/b/.."), "/");
        assert_eq!(basename("/a/b.js", Some(".js")), "b");
        assert_eq!(relative("/a/b", "/a/c/d"), "../c/d");
        assert_eq!(path_to_file_url("/a b/é"), "file:///a%20b/%C3%A9");
        assert_eq!(file_url_to_path("file:///a%20b/%C3%A9").unwrap(), "/a b/é");
    }
}
