//! URL normalization and safety decisions of `markdown/render.tsx`:
//! `normalizeUri` (micromark-util-sanitize-uri), the protocol allowlists for
//! links and images, the Desktop media routes, the per-mount cache-busting
//! `load` tag, and the inline-code HTTP URL recognition.

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

/// Characters `encodeURIComponent` escapes; the oracle passes everything
/// outside `[!#$&-;=?-Z_a-z~]` plus all non-ASCII through it. Encoding the
/// complement of that set with this table reproduces it exactly.
const ENCODE_URI_COMPONENT_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'%')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'*')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b'<')
    .add(b'>')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

fn encode_uri_component_char(c: char) -> String {
    utf8_percent_encode(&c.to_string(), ENCODE_URI_COMPONENT_SET).to_string()
}

fn is_ascii_alphanumeric_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

/// Normalize a URL: encode unsafe characters with percent-encoding, skipping
/// already encoded sequences (`normalizeUri` of micromark-util-sanitize-uri).
pub fn normalize_uri(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut result = String::with_capacity(value.len());
    #[allow(unused_assignments)]
    let mut index = 0;
    let mut start = 0;
    // Operate on chars but track byte positions; the input is valid UTF-8 so
    // ASCII-range scanning is byte-safe.
    let chars: Vec<(usize, char)> = value.char_indices().collect();
    let mut ci = 0;
    while ci < chars.len() {
        let (byte_index, c) = chars[ci];
        index = byte_index;
        let mut replace: Option<String> = None;
        let mut skip_bytes = 0;
        let code = c as u32;
        if c == '%'
            && bytes
                .get(index + 1)
                .is_some_and(|b| is_ascii_alphanumeric_byte(*b))
            && bytes
                .get(index + 2)
                .is_some_and(|b| is_ascii_alphanumeric_byte(*b))
        {
            // A correct percent-encoded value passes through.
            skip_bytes = 2;
        } else if code < 128 {
            // ASCII outside `[!#$&-;=?-Z_a-z~]` is encoded.
            let allowed = matches!(
                c,
                '!' | '#'
                    | '$'
                    | '&'
                    | '\''
                    | '('
                    | ')'
                    | '*'
                    | '+'
                    | ','
                    | '-'
                    | '.'
                    | '/'
                    | ':'
                    | ';'
                    | '='
                    | '?'
                    | '@'
                    | 'A'..='Z'
                    | '_'
                    | 'a'..='z'
                    | '~'
            );
            if !allowed {
                replace = Some(encode_uri_component_char(c));
            }
        } else {
            // Unicode scalar values are encoded as UTF-8 — the oracle's
            // surrogate-pair arm, with Rust chars never being lone surrogates.
            replace = Some(encode_uri_component_char(c));
        }
        if let Some(encoded) = replace {
            result.push_str(&value[start..index]);
            result.push_str(&encoded);
            start = index + skip_bytes + c.len_utf8();
        }
        if skip_bytes > 0 {
            // Skip the two hex digits of a valid escape.
            let mut remaining = skip_bytes;
            while remaining > 0 {
                ci += 1;
                if ci < chars.len() {
                    remaining -= chars[ci].1.len_utf8();
                } else {
                    break;
                }
            }
            // start already covers the escape when no replacement occurred.
        }
        ci += 1;
    }
    result.push_str(&value[start..]);
    result
}

/// A URL safe for injection as a link/image destination, or an empty string
/// (`sanitizeUrl` of `render.tsx`): explicit local file paths, executable and
/// embedded-document protocols, and unparsable destinations are rejected.
pub fn sanitize_url(url: &str) -> String {
    if crate::units::u146c::is_explicit_file_path(url) {
        return String::new();
    }
    match url::Url::parse(url) {
        Ok(parsed) => match parsed.scheme() {
            "javascript" | "vbscript" | "data" | "blob" => String::new(),
            _ => url.to_string(),
        },
        // Relative and otherwise unparsable destinations are disallowed
        // alongside disallowed protocols.
        Err(_) => String::new(),
    }
}

/// Absolute HTTP(S) image URL, or nothing (`remoteImageUrl`).
pub fn remote_image_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    match parsed.scheme() {
        "http" | "https" => Some(url.to_string()),
        _ => None,
    }
}

/// Authenticated Host media routes as the Desktop application addresses them.
pub const DESKTOP_MEDIA_ROUTES: [&str; 3] = [
    "dsh-app://app/api/file?",
    "dsh-app://app/api/plugin-market/detail-file?",
    "dsh-app://app/api/plugin-manager/detail-file?",
];

/// Rewritten images may use Web media protocols or the Desktop application's
/// media routes (`vocabularyImageUrl`).
pub fn vocabulary_image_url(url: &str) -> Option<String> {
    let Ok(parsed) = url::Url::parse(url) else {
        return None;
    };
    match parsed.scheme() {
        "http" | "https" | "blob" | "data" => Some(url.to_string()),
        _ if DESKTOP_MEDIA_ROUTES
            .iter()
            .any(|route| url.starts_with(route)) =>
        {
            Some(url.to_string())
        }
        _ => None,
    }
}

/// Tag a Host file-route image URL with its mount's load number. Browsers
/// reuse a same-URL image within one document despite `no-store`, so without
/// the tag a newly rendered image of a rewritten file would show the earlier
/// bytes. URLs outside the `api/file` route stay unchanged; an unparsable
/// owner-supplied URL is emitted as before.
pub fn fresh_image_url(url: &str, load: u64) -> String {
    let Ok(mut fresh) = url::Url::parse(url) else {
        return url.to_string();
    };
    if !fresh.path().ends_with("/api/file") {
        return url.to_string();
    }
    // Appending preserves the resolver's existing query encoding.
    let query = fresh.query().unwrap_or("");
    let joined = if query.is_empty() {
        format!("load={load}")
    } else {
        format!("{query}&load={load}")
    };
    fresh.set_query(Some(&joined));
    fresh.into()
}

/// The complete inline-code value when it is exactly an absolute HTTP(S) URL
/// (no surrounding whitespace); anything else stays inert code.
pub fn inline_code_http_url(value: &str) -> Option<String> {
    if value.trim() != value {
        return None;
    }
    let parsed = url::Url::parse(value).ok()?;
    match parsed.scheme() {
        "http" | "https" => Some(value.to_string()),
        _ => None,
    }
}

/// The displayable source for one image destination (`imageSource`):
/// absolute HTTP(S) as authored, otherwise the context's local-path
/// vocabulary when it vouches for the destination. Either miss leaves the
/// authored fallback (alt text) to the caller.
pub fn image_source(
    url: &str,
    path_images_resolve: Option<&dyn Fn(&str) -> Option<String>>,
    load: u64,
) -> Option<String> {
    let normalized = sanitize_url(&normalize_uri(url));
    if let Some(remote) = remote_image_url(&normalized) {
        return Some(remote);
    }
    if normalized.is_empty() && !url.is_empty() {
        // sanitize_url emptied a non-file destination: no remote, and the
        // vocabulary still receives the authored value below (the oracle
        // resolves the authored destination regardless of the remote miss).
    }
    let rewritten = path_images_resolve.and_then(|resolve| resolve(url))?;
    let allowed = vocabulary_image_url(&rewritten)?;
    Some(fresh_image_url(&allowed, load))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_uri_encodes_unsafe_characters_and_keeps_valid_escapes() {
        assert_eq!(normalize_uri("https://x.com/a b"), "https://x.com/a%20b");
        assert_eq!(normalize_uri("https://x.com/a%20b"), "https://x.com/a%20b");
        assert_eq!(normalize_uri("/x/你"), "/x/%E4%BD%A0");
        // asciiAlphanumeric gates the passthrough, so `%zz` (letters) survives
        // verbatim while `% z` encodes its percent sign.
        assert_eq!(normalize_uri("/%zz"), "/%zz");
        assert_eq!(normalize_uri("/% z"), "/%25%20z");
        // Allowed ASCII passes unchanged.
        assert_eq!(
            normalize_uri("https://x.com/p?q=1&r=2#f"),
            "https://x.com/p?q=1&r=2#f"
        );
        assert_eq!(normalize_uri("a'b"), "a'b");
        assert_eq!(normalize_uri("a(b"), "a(b");
    }

    #[test]
    fn sanitize_url_rejects_executable_embedded_and_relative_destinations() {
        assert_eq!(sanitize_url("javascript:alert(1)"), "");
        assert_eq!(sanitize_url("vbscript:x"), "");
        assert_eq!(sanitize_url("data:text/html,x"), "");
        assert_eq!(sanitize_url("blob:https://x/y"), "");
        assert_eq!(sanitize_url("relative/path"), "");
        assert_eq!(sanitize_url("./file.rs"), "");
        assert_eq!(sanitize_url("#fragment"), "");
        assert_eq!(
            sanitize_url("https://example.com/x"),
            "https://example.com/x"
        );
        assert_eq!(sanitize_url("mailto:a@b.c"), "mailto:a@b.c");
    }

    #[test]
    fn image_vocabularies_and_freshness() {
        assert_eq!(
            remote_image_url("https://x/i.png").as_deref(),
            Some("https://x/i.png")
        );
        assert!(remote_image_url("data:image/png;base64,x").is_none());
        assert!(vocabulary_image_url("data:image/png;base64,x").is_some());
        assert!(vocabulary_image_url("dsh-app://app/api/file?p=%2Fx").is_some());
        assert!(vocabulary_image_url("file:///etc/passwd").is_none());
        // `load` tagging appends to the api/file route only.
        assert_eq!(
            fresh_image_url("https://h/api/file?p=%2Fx", 3),
            "https://h/api/file?p=%2Fx&load=3"
        );
        assert_eq!(
            fresh_image_url("https://h/api/file", 3),
            "https://h/api/file?load=3"
        );
        assert_eq!(fresh_image_url("https://h/other", 3), "https://h/other");
    }

    #[test]
    fn inline_code_urls_are_exact_http_or_https() {
        assert_eq!(
            inline_code_http_url("https://example.com"),
            Some("https://example.com".to_string())
        );
        assert!(inline_code_http_url(" https://example.com").is_none());
        assert!(inline_code_http_url("ftp://example.com").is_none());
        assert!(inline_code_http_url("example.com").is_none());
    }

    #[test]
    fn image_source_resolves_remote_then_vocabulary() {
        assert_eq!(
            image_source("https://x/i.png", None, 1).as_deref(),
            Some("https://x/i.png")
        );
        // Local paths fall to the vocabulary; api/file results gain the load tag.
        let resolve = |_: &str| Some("https://h/api/file?p=%2Fx".to_string());
        assert_eq!(
            image_source("/local/i.png", Some(&resolve), 5).as_deref(),
            Some("https://h/api/file?p=%2Fx&load=5")
        );
        // No vocabulary: the alt-text fallback.
        assert!(image_source("/local/i.png", None, 1).is_none());
    }
}
