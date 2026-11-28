//! KaTeX stylesheet selection and WOFF2 source filtering from `apps/web/katex-fonts.ts`.

use std::error::Error;
use std::fmt::{Display, Formatter};

/// Vite plugin name exposed by the TypeScript adapter.
pub const KATEX_WOFF2_PLUGIN_NAME: &str = "dsh-katex-woff2-fonts";
/// Exact failure used when a font-face has no usable WOFF2 URL source.
pub const KATEX_WOFF2_ERROR: &str = "KaTeX font face requires a WOFF2 source";

/// Build-transform failure with the TypeScript adapter's exact diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBuildError(pub String);

impl Display for WebBuildError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl Error for WebBuildError {}

/// Static Vite plugin identity. Runtime hook execution is represented by
/// [`transform_katex_stylesheet`] so the native build owns the same semantics
/// without embedding Vite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KatexWoff2FontsPlugin {
    pub name: &'static str,
    pub enforce: &'static str,
}

pub fn katex_woff2_fonts() -> KatexWoff2FontsPlugin {
    KatexWoff2FontsPlugin {
        name: KATEX_WOFF2_PLUGIN_NAME,
        enforce: "pre",
    }
}

/// Match `/node_modules/katex/dist/katex(.min)?.css` after Vite id slash normalization.
pub fn is_katex_stylesheet_id(id: &str) -> bool {
    let normalized = id.replace('\\', "/");
    const MARK: &str = "/node_modules/katex/dist/katex";
    let Some(position) = normalized.find(MARK) else {
        return false;
    };
    let tail = &normalized[position + MARK.len()..];
    if let Some(rest) = tail.strip_prefix(".css") {
        return rest.is_empty() || rest.starts_with('?');
    }
    if let Some(rest) = tail.strip_prefix(".min.css") {
        return rest.is_empty() || rest.starts_with('?');
    }
    false
}

fn find_rule_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = open;
    let mut quote = None::<u8>;
    let mut comment = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if comment {
            if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
                comment = false;
                index += 1;
            }
        } else if let Some(active) = quote {
            if byte == b'\\' {
                index += 1;
            } else if byte == active {
                quote = None;
            }
        } else if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            comment = true;
            index += 1;
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

fn split_sources(value: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = value.as_bytes();
    let mut start = 0usize;
    let mut parens = 0usize;
    let mut quote = None::<u8>;
    for (index, &byte) in bytes.iter().enumerate() {
        if let Some(active) = quote {
            if byte == b'\\' {
                continue;
            }
            if byte == active {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'(' {
            parens += 1;
        } else if byte == b')' {
            parens = parens.saturating_sub(1);
        } else if byte == b',' && parens == 0 {
            parts.push(&value[start..index]);
            start = index + 1;
        }
    }
    parts.push(&value[start..]);
    parts
}

fn is_woff2_url_source(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    if !lower.contains("url(") {
        return false;
    }
    let Some(format_at) = lower.find("format(") else {
        return false;
    };
    let after = lower[format_at + "format(".len()..].trim_start();
    let after = after
        .strip_prefix('"')
        .or_else(|| after.strip_prefix('\''))
        .unwrap_or(after);
    after.starts_with("woff2")
}

fn filter_src_value(value: &str) -> Result<String, WebBuildError> {
    let sources: Vec<&str> = split_sources(value)
        .into_iter()
        .map(str::trim)
        .filter(|source| is_woff2_url_source(source))
        .collect();
    if sources.is_empty() {
        return Err(WebBuildError(KATEX_WOFF2_ERROR.into()));
    }
    Ok(sources.join(", "))
}

/// Rewrite one `@font-face` block body by dropping every non-WOFF2 URL source.
pub fn filter_font_face_body(body: &str) -> Result<String, WebBuildError> {
    let bytes = body.as_bytes();
    let mut output = String::with_capacity(body.len());
    let mut copied = 0usize;
    let mut position = 0usize;
    let mut descriptors = 0usize;
    while position < bytes.len() {
        // A source descriptor starts at the rule body or after a semicolon,
        // allowing whitespace before the property name.
        let mut start = position;
        while start < bytes.len() && bytes[start].is_ascii_whitespace() {
            start += 1;
        }
        let prefix = body[..start].trim_end();
        let boundary = prefix.is_empty() || prefix.ends_with(';');
        if boundary
            && body[start..].len() >= 3
            && body[start..start + 3].eq_ignore_ascii_case("src")
            && start + 3 < bytes.len()
        {
            let mut colon = start + 3;
            while colon < bytes.len() && bytes[colon].is_ascii_whitespace() {
                colon += 1;
            }
            if colon < bytes.len() && bytes[colon] == b':' {
                let value_start = colon + 1;
                let mut value_end = value_start;
                let mut quote = None::<u8>;
                let mut parens = 0usize;
                while value_end < bytes.len() {
                    let byte = bytes[value_end];
                    if let Some(active) = quote {
                        if byte == active {
                            quote = None;
                        }
                    } else if byte == b'\'' || byte == b'"' {
                        quote = Some(byte);
                    } else if byte == b'(' {
                        parens += 1;
                    } else if byte == b')' {
                        parens = parens.saturating_sub(1);
                    } else if byte == b';' && parens == 0 {
                        break;
                    }
                    value_end += 1;
                }
                descriptors += 1;
                output.push_str(&body[copied..value_start]);
                output.push_str(&filter_src_value(&body[value_start..value_end])?);
                copied = value_end;
                position = value_end;
                continue;
            }
        }
        position += 1;
    }
    if descriptors == 0 {
        return Err(WebBuildError(KATEX_WOFF2_ERROR.into()));
    }
    output.push_str(&body[copied..]);
    Ok(output)
}

/// Transformed stylesheet result matching Vite's `{ code, map }` shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KatexTransformOutput {
    pub code: String,
    pub map: Option<String>,
}

/// Transform the installed KaTeX stylesheet. Non-matching ids return `None`,
/// exactly like the Vite hook returning `undefined`.
pub fn transform_katex_stylesheet(
    code: &str,
    id: &str,
) -> Result<Option<KatexTransformOutput>, WebBuildError> {
    if !is_katex_stylesheet_id(id) {
        return Ok(None);
    }
    let mut output = String::with_capacity(code.len());
    let mut copied = 0usize;
    let mut search = 0usize;
    while let Some(relative) = code[search..].to_ascii_lowercase().find("@font-face") {
        let rule = search + relative;
        let Some(open_relative) = code[rule..].find('{') else {
            break;
        };
        let open = rule + open_relative;
        let Some(close) = find_rule_end(code, open) else {
            break;
        };
        output.push_str(&code[copied..open + 1]);
        output.push_str(&filter_font_face_body(&code[open + 1..close])?);
        copied = close;
        search = close + 1;
    }
    output.push_str(&code[copied..]);
    Ok(Some(KatexTransformOutput {
        code: output,
        // Lightningcss emits a remapped sourcemap. The native filter preserves
        // all non-source bytes and currently has no Lightningcss-compatible map
        // emitter; native adapters must therefore treat the map as absent.
        map: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_the_installed_katex_stylesheets() {
        for id in [
            "/repo/node_modules/katex/dist/katex.css",
            "/repo/node_modules/katex/dist/katex.min.css?inline",
            "C:\\repo\\node_modules\\katex\\dist\\katex.css",
        ] {
            assert!(is_katex_stylesheet_id(id), "{id}");
        }
        for id in [
            "/repo/node_modules/katex/dist/katex.cssx",
            "/repo/node_modules/katex/dist/other.css",
            "/repo/src/katex.css",
        ] {
            assert!(!is_katex_stylesheet_id(id), "{id}");
        }
    }

    #[test]
    fn drops_non_woff2_sources_and_preserves_other_descriptors() {
        let input = "@font-face{font-family:KaTeX_AMS;src:url(fonts/a.woff2) format(\"woff2\"),url(fonts/a.woff) format(\"woff\"),url(fonts/a.ttf) format(\"truetype\");font-weight:normal}";
        let output = transform_katex_stylesheet(input, "/x/node_modules/katex/dist/katex.min.css")
            .unwrap()
            .unwrap();
        assert!(
            output
                .code
                .contains("src:url(fonts/a.woff2) format(\"woff2\");")
        );
        assert!(!output.code.contains("fonts/a.woff)"));
        assert!(output.code.contains("font-family:KaTeX_AMS"));
    }

    #[test]
    fn rejects_faces_without_a_woff2_url() {
        let error = transform_katex_stylesheet(
            "@font-face{src:url(x.woff) format(\"woff\")}",
            "/x/node_modules/katex/dist/katex.css",
        )
        .unwrap_err();
        assert_eq!(error.to_string(), KATEX_WOFF2_ERROR);
    }
}
