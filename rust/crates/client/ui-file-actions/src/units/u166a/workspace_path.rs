//! Browser-safe workspace path addressing needed by file-action menu sources.

use url::Url;

fn windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}

/// Whether a path is absolute in either spelling the Host accepts.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || windows_style_path(path)
}

fn encode_uri_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                *byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(char::from(*byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Address a decoded absolute file path through the authenticated file route.
/// Returns None for unsupported transports, relative paths, UNC-like paths and controls.
pub fn file_media_url(base: &str, path: &str) -> Option<String> {
    if (!base.starts_with("http:")
        && !base.starts_with("https:")
        && !base.starts_with("dsh-app://app/"))
        || !is_absolute_workspace_path(path)
        || matches!(path.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..])
        || path.chars().any(|c| (c as u32) <= 0x1f || c == '\u{7f}')
    {
        return None;
    }
    let base = Url::parse(base).ok()?;
    let relative = format!("api/file?path={}", encode_uri_component(path));
    Some(base.join(&relative).ok()?.to_string())
}

/// Final segment after either separator, exactly as the menu oracle slices paths.
pub fn final_path_segment(path: &str) -> &str {
    let cut = path.rfind(['/', '\\']).map_or(0, |index| index + 1);
    &path[cut..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_urls_encode_native_paths() {
        assert_eq!(
            file_media_url("https://app.example/ui/", "/tmp/a b#.png").as_deref(),
            Some("https://app.example/ui/api/file?path=%2Ftmp%2Fa%20b%23.png")
        );
        assert_eq!(
            file_media_url("dsh-app://app/", "C:\\a b.png").as_deref(),
            Some("dsh-app://app/api/file?path=C%3A%5Ca%20b.png")
        );
        assert_eq!(file_media_url("https://app.example/", "relative.png"), None);
        assert_eq!(file_media_url("file:///app/", "/tmp/a.png"), None);
        assert_eq!(file_media_url("https://app.example/", "/\\mixed"), None);
        assert_eq!(file_media_url("https://app.example/", "\\/mixed"), None);
    }

    #[test]
    fn final_segment_uses_both_separators_without_trimming() {
        assert_eq!(final_path_segment("a/b\\c.png"), "c.png");
        assert_eq!(final_path_segment("a/b/"), "");
    }
}
