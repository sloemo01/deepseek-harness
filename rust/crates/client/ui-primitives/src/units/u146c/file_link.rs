//! Local Markdown destinations accepted by the file-preview callback, Windows
//! path destination preservation, and standalone local-image recovery
//! (`markdown/file-link.ts`, `markdown/windows-path-destinations.ts`,
//! `markdown/local-image-syntax.ts`).

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};

/// Characters `decodeURIComponent` leaves alone; everything else in a path may
/// round-trip through UTF-8 percent encoding. Used only by tests.
#[allow(dead_code)]
const PATH_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`');

/// Re-encode helper mirroring `encodeURIComponent` for path segments.
#[allow(dead_code)]
pub(crate) fn encode_uri_component(value: &str) -> String {
    utf8_percent_encode(value, PATH_ENCODE_SET).to_string()
}

/// Recognize a relative, rooted, or absolute Windows path before URL parsing.
///
/// `/^(?:[\\/]|\.{1,2}[\\/]|[a-z]:[\\/])/i` — a filesystem prefix makes the
/// destination unambiguous.
pub fn is_explicit_file_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.first().is_some_and(|b| matches!(b, b'/' | b'\\')) {
        return true;
    }
    // `.\` `../` `..\` `./` prefixes.
    if bytes.len() >= 2 && bytes[0] == b'.' && matches!(bytes[1], b'/' | b'\\') {
        return true;
    }
    if bytes.len() >= 3 && bytes[0] == b'.' && bytes[1] == b'.' && matches!(bytes[2], b'/' | b'\\')
    {
        return true;
    }
    // `[a-z]:[\\/]` drive-rooted Windows path.
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// A decoded file destination: the local path and optional first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLink {
    pub path: String,
    pub line: Option<u64>,
}

/// Percent-decode like `decodeURIComponent`: malformed escapes and invalid
/// UTF-8 sequences are errors, never replacement characters.
fn decode_uri_component(value: &str) -> Option<String> {
    // Reject a stray '%' that does not start two hex digits, matching
    // decodeURIComponent's URIError rather than a silent passthrough.
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 3 > bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return None;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    Some(
        percent_decode_str(value)
            .decode_utf8()
            .ok()?
            .into_owned(),
    )
}

/// Parse the trailing `:line` or `:line-column` / `:line-end` suffix.
/// Returns `(suffix_len, line, end)` for `/:(\d+)(?::\d+|-(\d+))?$/`, taking
/// the leftmost colon from which the pattern matches to the end of the string.
fn line_suffix(destination: &str) -> Option<(usize, u64, Option<u64>)> {
    for (index, byte) in destination.bytes().enumerate() {
        if byte != b':' {
            continue;
        }
        if let Some((line, end)) = parse_tail(&destination[index..]) {
            return Some((destination.len() - index, line, end));
        }
    }
    None
}

/// Parse `:(\d+)(?::\d+|-(\d+))?$` anchored at both ends.
fn parse_tail(tail: &str) -> Option<(u64, Option<u64>)> {
    let rest = tail.strip_prefix(':')?;
    let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    let line: u64 = rest[..digits_len].parse().ok()?;
    let remainder = &rest[digits_len..];
    if remainder.is_empty() {
        return Some((line, None));
    }
    let sep = remainder.as_bytes()[0];
    if sep != b':' && sep != b'-' {
        return None;
    }
    let second_digits = remainder[1..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    if second_digits == 0 || second_digits != remainder.len() - 1 {
        return None;
    }
    // `:\d+` is a column (consumed, not selected); `-\d+` is the end line.
    let value: u64 = remainder[1..].parse().ok()?;
    if sep == b'-' {
        Some((line, Some(value)))
    } else {
        Some((line, None))
    }
}

/// Decode a file destination with a fragment, line range, or line/column suffix.
///
/// Explicit relative, slash/backslash-rooted, and Windows drive paths take
/// precedence over URLs. Other parseable absolute URLs are not file links.
/// Fragments take precedence over colon suffixes; invalid locations open the
/// file without selecting a line. Columns are consumed but not selected.
/// Percent-encode literal `?`, `#`, and numeric colon suffixes in filenames.
pub fn parse_file_link(value: &str) -> Option<FileLink> {
    let hash = value.find('#');
    let destination = match hash {
        Some(index) => &value[..index],
        None => value,
    };
    if destination.contains('?') {
        return None;
    }
    let mut path = decode_uri_component(destination)?;
    if path.is_empty() || path.chars().any(|c| ('\u{0}'..='\u{1f}').contains(&c) || c == '\u{7f}')
    {
        return None;
    }
    if !is_explicit_file_path(&path) && url::Url::parse(&path).is_ok() {
        return None;
    }
    let suffix = if hash.is_none() {
        line_suffix(destination)
    } else {
        None
    };
    if let Some((len, _, _)) = suffix {
        path = path[..path.len() - len].to_string();
    }
    if path.is_empty() {
        return None;
    }
    // Fragment form: `L(\d+)(?:-L(\d+))?$`.
    let fragment_match = hash.and_then(|index| parse_fragment_lines(&value[index + 1..]));
    let (line, end) = match (suffix, fragment_match) {
        (Some((_, line, end)), _) => (Some(line), end),
        (None, Some((line, end))) => (Some(line), end),
        (None, None) => (None, None),
    };
    let (line, end) = match (line, end) {
        (Some(line), end) => (line, end.unwrap_or(line)),
        (None, _) => return Some(FileLink { path, line: None }),
    };
    if line < 1 || end < line {
        return Some(FileLink { path, line: None });
    }
    Some(FileLink {
        path,
        line: Some(line),
    })
}

/// Parse the `#L5` / `#L5-L9` fragment form.
fn parse_fragment_lines(fragment: &str) -> Option<(u64, Option<u64>)> {
    let rest = fragment.strip_prefix('L')?;
    let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    let line: u64 = rest[..digits_len].parse().ok()?;
    let remainder = &rest[digits_len..];
    if remainder.is_empty() {
        return Some((line, None));
    }
    let end = remainder.strip_prefix("-L")?;
    if end.bytes().all(|b| b.is_ascii_digit()) && !end.is_empty() {
        Some((line, end.parse().ok()))
    } else {
        None
    }
}

/// A raw destination is a Windows path when it has a backslash and no URL
/// scheme, and either has no `/` or has a backslash before a letter or digit,
/// which CommonMark cannot read as an escape. A drive letter is not a scheme.
pub fn is_windows_path(raw: &str) -> bool {
    if !raw.contains('\\') {
        return false;
    }
    // `^[a-z][a-z\d+.-]+:` scheme prefix.
    let mut chars = raw.chars();
    if chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        let scheme_len = raw[1..]
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
            .count();
        if scheme_len >= 1 && raw.as_bytes().get(1 + scheme_len) == Some(&b':') {
            return false;
        }
    }
    if !raw.contains('/') {
        return true;
    }
    // `\` followed by a Unicode letter or number.
    let mut previous_backslash = false;
    for c in raw.chars() {
        if previous_backslash && (c.is_alphanumeric()) {
            return true;
        }
        previous_backslash = c == '\\';
    }
    false
}

/// The named character references CommonMark decodes that can occur in a
/// filesystem destination. Numeric references (`&#35;`, `&#x22;`) decode for
/// every value; the full HTML5 named table is a micromark dependency asset
/// and only its path-relevant members are ported here.
fn decode_named_reference(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "deg" => '°',
        "plusmn" => '±',
        "middot" => '·',
        "laquo" => '«',
        "raquo" => '»',
        "times" => '×',
        "divide" => '÷',
        _ => return None,
    })
}

/// Port of micromark's `decodeString` for the destination shapes that reach it
/// after backslash doubling: backslash pairs collapse to one literal backslash,
/// `\<ascii punctuation>` unescapes, and character references decode.
fn decode_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\' && index + 1 < chars.len() {
            let next = chars[index + 1];
            // Only ASCII punctuation unescapes; the doubling pass means most
            // pairs here are literal `\\`.
            if next.is_ascii_punctuation() {
                out.push(next);
                index += 2;
                continue;
            }
            out.push(c);
            index += 1;
            continue;
        }
        if c == '&' {
            // Numeric references.
            if index + 2 < chars.len() && chars[index + 1] == '#' {
                let hex = chars[index + 2] == 'x' || chars[index + 2] == 'X';
                let digits_start = if hex { index + 3 } else { index + 2 };
                let mut end = digits_start;
                while end < chars.len()
                    && if hex {
                        chars[end].is_ascii_hexdigit()
                    } else {
                        chars[end].is_ascii_digit()
                    }
                {
                    end += 1;
                }
                if end > digits_start && end < chars.len() && chars[end] == ';' {
                    let digits: String = chars[digits_start..end].iter().collect();
                    let code = u32::from_str_radix(&digits, if hex { 16 } else { 10 }).ok();
                    if let Some(point) = code.and_then(char::from_u32) {
                        out.push(point);
                        index = end + 1;
                        continue;
                    }
                }
            } else {
                // Named references end at ';'.
                let mut end = index + 1;
                while end < chars.len() && chars[end].is_ascii_alphanumeric() {
                    end += 1;
                }
                if end > index + 1 && end < chars.len() && chars[end] == ';' {
                    let name: String = chars[index + 1..end].iter().collect();
                    if let Some(decoded) = decode_named_reference(&name) {
                        out.push(decoded);
                        index = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(c);
        index += 1;
    }
    out
}

/// The `exitDestination` hook of the `windowsPathDestinations` mdast extension:
/// for a destination that is a Windows path every backslash stays literal
/// (doubling then decoding), while character references still decode; other
/// destinations keep the parser's own result.
///
/// * `parsed` — the destination as the CommonMark parser decoded it.
/// * `raw` — the raw source text of the destination token.
pub fn windows_destination_url(parsed: &str, raw: &str) -> String {
    if is_windows_path(raw) {
        decode_string(&raw.replace('\\', "\\\\"))
    } else {
        parsed.to_string()
    }
}

/// The recoverable standalone local image in `text`, when the paragraph source
/// is exactly one unescaped image-only reference whose destination contains a
/// bare space and classifies as an image (`markdown/local-image-syntax.ts`).
///
/// The file-type classification is the lane-local facade for
/// `FileTypeIcon.tsx` (owned by migration unit `u129a`): only the image
/// decision is needed here.
///
/// Returns `(alt, destination)`.
pub fn parse_local_image_reference(text: &str, is_image_path: impl Fn(&str) -> bool) -> Option<(String, String)> {
    // ^!\[([^\]\n]*)\]\(((?:\/(?!\/)|\.{1,2}\/|[a-z]:[\\/])[^\n<>()[\]"']+\.[a-z\d]+)\)$
    let inner = text.strip_prefix("![")?;
    let close = inner.find(']')?;
    let alt = &inner[..close];
    if alt.contains('\n') {
        return None;
    }
    let dest_part = inner[close + 1..].strip_prefix('(')?;
    let destination = dest_part.strip_suffix(')')?;
    // The destination prefix must be `/` (not `//`), `./`, `../`, or a drive root.
    let prefixed = if let Some(rest) = destination.strip_prefix('/') {
        !rest.starts_with('/')
    } else {
        destination.starts_with("./")
            || destination.starts_with("../")
            || is_drive_rooted(destination)
    };
    if !prefixed {
        return None;
    }
    if destination
        .chars()
        .any(|c| matches!(c, '\n' | '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\''))
    {
        return None;
    }
    // Must end in `.[a-z\d]+`.
    let dot = destination.rfind('.')?;
    let ext = &destination[dot + 1..];
    if ext.is_empty()
        || !ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    if !destination.contains(' ') || !is_image_path(destination) {
        return None;
    }
    Some((alt.to_string(), destination.to_string()))
}

fn is_drive_rooted(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(value: &str) -> Option<FileLink> {
        parse_file_link(value)
    }

    #[test]
    fn explicit_file_paths_cover_roots_relatives_and_drives() {
        assert!(is_explicit_file_path("/abs/path"));
        assert!(is_explicit_file_path("\\rooted"));
        assert!(is_explicit_file_path("./rel"));
        assert!(is_explicit_file_path("../up"));
        assert!(is_explicit_file_path("D:\\repo\\x"));
        assert!(is_explicit_file_path("d:/repo/x"));
        assert!(!is_explicit_file_path("bare"));
        assert!(!is_explicit_file_path("https://example.com"));
    }

    #[test]
    fn file_links_decode_percent_escapes_and_reject_malformed() {
        assert_eq!(
            link("./my%20file.txt"),
            Some(FileLink {
                path: "./my file.txt".into(),
                line: None
            })
        );
        assert!(link("./bad%zz.txt").is_none());
        assert!(link("./bad%2.txt").is_none());
    }

    #[test]
    fn file_links_reject_urls_queries_controls_and_fragments_without_path() {
        assert!(link("https://example.com/x").is_none());
        assert!(link("./x?query").is_none());
        assert!(link("./\u{7}bell").is_none());
        assert!(link("").is_none());
    }

    #[test]
    fn colon_line_suffixes_and_columns() {
        assert_eq!(
            link("./src/main.rs:12"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: Some(12)
            })
        );
        // Columns are consumed but not selected.
        assert_eq!(
            link("./src/main.rs:12:4"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: Some(12)
            })
        );
        // Line ranges select the first line.
        assert_eq!(
            link("./src/main.rs:12-18"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: Some(12)
            })
        );
        // Invalid ranges drop the line but keep the file.
        assert_eq!(
            link("./src/main.rs:18-12"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: None
            })
        );
        assert_eq!(
            link("./src/main.rs:0"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: None
            })
        );
    }

    #[test]
    fn fragment_lines_take_precedence_shape() {
        assert_eq!(
            link("./src/main.rs#L12"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: Some(12)
            })
        );
        assert_eq!(
            link("./src/main.rs#L12-L18"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: Some(12)
            })
        );
        assert_eq!(
            link("./src/main.rs#Lx"),
            Some(FileLink {
                path: "./src/main.rs".into(),
                line: None
            })
        );
    }

    #[test]
    fn windows_paths_keep_every_backslash_literal() {
        assert!(is_windows_path("D:\\repo\\.github"));
        assert!(!is_windows_path("https://x/y\\z"));
        assert!(!is_windows_path("no backslash"));
        // Backslash before punctuation with no slash elsewhere stays a windows path.
        assert!(is_windows_path("D:\\repo\\(x)"));
        // Forward slashes without a letter/digit backslash pair disqualify.
        assert!(!is_windows_path("a/b\\-c"));
        assert_eq!(
            windows_destination_url("D:\\repo.github", "D:\\repo\\.github"),
            "D:\\repo\\.github"
        );
        // Non-windows destinations parse unchanged.
        assert_eq!(windows_destination_url("./a b", "./a b"), "./a b");
        // Character references still decode inside windows paths.
        assert_eq!(
            windows_destination_url("x", "D:\\a&amp;b\\c"),
            "D:\\a&b\\c"
        );
    }

    #[test]
    fn local_image_references_need_spaces_and_image_type() {
        let image = |path: &str| path.ends_with(".png") || path.ends_with(".jpg");
        assert_eq!(
            parse_local_image_reference("![alt text](./my image.png)", image),
            Some(("alt text".into(), "./my image.png".into()))
        );
        // No bare space: unambiguous standard syntax, left alone.
        assert!(parse_local_image_reference("![a](./image.png)", image).is_none());
        // Not an image type.
        assert!(parse_local_image_reference("![a](./my file.txt)", image).is_none());
        // Not a rooted/relative/drive destination.
        assert!(parse_local_image_reference("![a](my image.png)", image).is_none());
        // Windows drive path.
        assert_eq!(
            parse_local_image_reference("![x](D:\\my pics\\a.png)", image)
                .map(|(alt, _)| alt),
            Some("x".into())
        );
    }
}
