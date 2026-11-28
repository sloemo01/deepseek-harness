//! Markdown frontmatter and authenticated local-image URL behavior.

use dsh_prelude::yaml_rust2::{Yaml, YamlLoader};

use crate::units::u166a::workspace::{
    decode_uri_component, file_media_url, is_absolute_workspace_path, path_parts_of,
};

/// Frontmatter source between delimiters and the Markdown body after it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontmatterSplit {
    pub source: String,
    pub body: String,
}

fn line_end(text: &str, start: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    let end = index;
    if index < bytes.len() {
        index += 1;
    }
    (end, index)
}

fn delimiter(line: &str, opening: bool) -> bool {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let trimmed = line.trim_end_matches([' ', '\t']);
    if opening {
        trimmed == "---"
    } else {
        trimmed == "---" || trimmed == "..."
    }
}

/// Split leading YAML frontmatter with the exact delimiter regular expression's
/// capture semantics. An unterminated opening rule remains Markdown.
pub fn split_frontmatter(text: &str) -> Option<FrontmatterSplit> {
    let bom = usize::from(text.starts_with('\u{feff}')) * '\u{feff}'.len_utf8();
    let first = &text[bom..];
    let (first_content_end, first_next) = line_end(first, 0);
    if !delimiter(&first[..first_content_end], true) {
        return None;
    }
    let content_start = bom + first_next;
    let mut line_start = content_start;
    while line_start <= text.len() {
        let (content_end, next) = line_end(text, line_start);
        let line = &text[line_start..content_end];
        if delimiter(line, false) {
            // The regex capture ends before the line terminator that introduces
            // the closing delimiter. For an immediate closing delimiter there is
            // no such terminator and the capture is empty.
            let capture_end = if line_start == content_start {
                content_start
            } else {
                let bytes = text.as_bytes();
                if line_start >= 2 && &bytes[line_start - 2..line_start] == b"\r\n" {
                    line_start - 2
                } else {
                    line_start.saturating_sub(1)
                }
            };
            let source = text[content_start..capture_end].to_owned();
            let body = if next >= text.len() && content_end == text.len() {
                String::new()
            } else {
                text[next..].to_owned()
            };
            return Some(FrontmatterSplit { source, body });
        }
        if next >= text.len() {
            return None;
        }
        line_start = next;
    }
    None
}

/// One top-level frontmatter field; `block` marks collection or alias syntax
/// whose authored YAML is displayed rather than a resolved prose string.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontmatterField {
    pub key: String,
    pub value: String,
    pub block: bool,
}

#[derive(Clone, Debug)]
struct TopLevelLine<'a> {
    key_text: &'a str,
    inline_value: &'a str,
    block_lines: Vec<&'a str>,
    complex_key: bool,
}

fn indent_width(line: &str) -> usize {
    line.as_bytes()
        .iter()
        .take_while(|byte| **byte == b' ')
        .count()
}

fn top_level_lines(source: &str) -> Vec<TopLevelLine<'_>> {
    let lines: Vec<&str> = source.lines().collect();
    let mut starts = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() || trimmed.trim_start().starts_with('#') {
            continue;
        }
        if indent_width(line) == 0 {
            starts.push(index);
        }
    }
    let mut result = Vec::new();
    for (position, start) in starts.iter().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(lines.len());
        let line = lines[*start];
        let (key_text, inline_value, complex_key) = if let Some(rest) = line.strip_prefix("? ") {
            (rest.trim(), "", true)
        } else if let Some((key, value)) = line.split_once(':') {
            (key.trim(), value.trim_start(), false)
        } else {
            (line.trim(), "", false)
        };
        let block_lines = lines[*start + 1..end]
            .iter()
            .copied()
            .filter(|line| !line.trim().is_empty())
            .collect();
        result.push(TopLevelLine {
            key_text,
            inline_value,
            block_lines,
            complex_key,
        });
    }
    result
}

fn display_scalar_key(key: &Yaml, authored: &str) -> String {
    match key {
        Yaml::String(value) => value.trim_end().to_owned(),
        Yaml::Real(value) => value.clone(),
        Yaml::Integer(value) => value.to_string(),
        Yaml::Boolean(value) => value.to_string(),
        Yaml::Null => authored.trim_end().to_owned(),
        _ => authored.trim_end().to_owned(),
    }
}

fn unindent_block(lines: &[&str]) -> String {
    let indent = lines.first().map(|line| indent_width(line)).unwrap_or(0);
    lines
        .iter()
        .map(|line| {
            let removable = indent_width(line).min(indent);
            &line[removable..]
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_owned()
}

fn authored_value(line: &TopLevelLine<'_>) -> String {
    if !line.inline_value.is_empty() {
        let mut authored = line.inline_value.trim_end();
        // YAML node ranges start at the anchored node rather than at its `&name`
        // anchor property, so aliases stay unexpanded while their anchor disappears.
        if authored.starts_with('&') {
            if let Some(space) = authored.find(char::is_whitespace) {
                authored = authored[space..].trim_start();
            }
        }
        return authored.to_owned();
    }
    unindent_block(&line.block_lines)
}

/// Resolve top-level YAML mapping fields exactly as the lazy TypeScript field
/// list presents them: string scalars use their resolved value, while numbers,
/// booleans, nulls, collections and aliases retain authored source text.
pub fn parse_fields(source: &str) -> Option<Vec<FrontmatterField>> {
    let documents = YamlLoader::load_from_str(source).ok()?;
    let contentless = source
        .lines()
        .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#'));
    let Some(document) = documents.first() else {
        return if contentless { Some(Vec::new()) } else { None };
    };
    match document {
        Yaml::Null => {
            return if contentless { Some(Vec::new()) } else { None };
        }
        Yaml::Hash(_) => {}
        _ => return None,
    }
    let Yaml::Hash(map) = document else {
        return None;
    };
    if map.is_empty() {
        return Some(Vec::new());
    }
    let lines = top_level_lines(source);
    if lines.len() < map.len() {
        return None;
    }
    let mut fields = Vec::new();
    for ((key, value), line) in map.iter().zip(lines.iter()) {
        let key_text = display_scalar_key(key, line.key_text);
        let (value_text, block) = match value {
            Yaml::String(value) => (value.trim_end().to_owned(), false),
            Yaml::Array(_) | Yaml::Hash(_) | Yaml::Alias(_) => (authored_value(line), true),
            Yaml::Real(_) | Yaml::Integer(_) | Yaml::Boolean(_) | Yaml::Null => {
                (authored_value(line), false)
            }
            Yaml::BadValue => (String::new(), false),
        };
        let key_text = if line.complex_key && key_text.is_empty() {
            line.key_text.trim_end().to_owned()
        } else {
            key_text
        };
        fields.push(FrontmatterField {
            key: key_text,
            value: value_text,
            block,
        });
    }
    Some(fields)
}

/// Build a file URL, resolving relative destinations beside the previewed file.
/// Query and fragment suffixes are not filename components. Relative resolution
/// deliberately concatenates the document directory and does not normalize `.` or `..`.
pub fn markdown_image_url(
    base: &str,
    document_path: Option<&str>,
    destination: &str,
) -> Option<String> {
    let suffix = destination.find(['?', '#']).unwrap_or(destination.len());
    let encoded = &destination[..suffix];
    let mut path = decode_uri_component(encoded).ok()?;
    if path.is_empty() {
        return None;
    }
    let bytes = path.as_bytes();
    let windows_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\');
    if !windows_drive {
        let scheme_like = bytes.first().is_some_and(u8::is_ascii_alphabetic)
            && path[..path.find(':').unwrap_or(path.len())]
                .chars()
                .enumerate()
                .all(|(index, c)| {
                    c.is_ascii_alphabetic()
                        || (index > 0 && (c.is_ascii_digit() || matches!(c, '+' | '.' | '-')))
                })
            && path.contains(':');
        if scheme_like {
            return None;
        }
    }
    if !is_absolute_workspace_path(&path) {
        let document_path = document_path?;
        let (directory, _) = path_parts_of(document_path);
        path = format!("{directory}{path}");
    }
    file_media_url(base, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_split_matches_regex_edges() {
        assert_eq!(
            split_frontmatter("\u{feff}---\ntitle: Test\n---\n# Hi"),
            Some(FrontmatterSplit {
                source: "title: Test".into(),
                body: "# Hi".into()
            })
        );
        assert_eq!(
            split_frontmatter("---\r\nname: x\r\n...\r\nBody"),
            Some(FrontmatterSplit {
                source: "name: x".into(),
                body: "Body".into()
            })
        );
        assert_eq!(
            split_frontmatter("---\n---\n# Next"),
            Some(FrontmatterSplit {
                source: String::new(),
                body: "# Next".into()
            })
        );
        assert_eq!(
            split_frontmatter("---\nname: x\n---"),
            Some(FrontmatterSplit {
                source: "name: x".into(),
                body: String::new()
            })
        );
        assert_eq!(split_frontmatter("---\nopen"), None);
        assert_eq!(split_frontmatter(" ---\nname: x\n---\nbody"), None);
    }

    #[test]
    fn frontmatter_fields_match_product_examples() {
        let source = [
            "name: pdf",
            "description: >-",
            "  Extract text",
            "  from PDF files.",
            "metadata:",
            "  tags: [docs, pdf]",
            "anchor: &list [a]",
            "copy: *list",
            "license:",
            "version: 1.0",
            "beta: true",
            "1: one",
            "? orphan",
        ]
        .join("\n");
        let fields = parse_fields(&source).unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            vec![
                "name",
                "description",
                "metadata",
                "anchor",
                "copy",
                "license",
                "version",
                "beta",
                "1",
                "orphan"
            ]
        );
        assert_eq!(
            fields
                .iter()
                .map(|field| field.value.as_str())
                .collect::<Vec<_>>(),
            vec![
                "pdf",
                "Extract text from PDF files.",
                "tags: [docs, pdf]",
                "[a]",
                "*list",
                "",
                "1.0",
                "true",
                "one",
                ""
            ]
        );
        assert!(parse_fields("name: [unclosed").is_none());
        assert_eq!(parse_fields("~"), None);
        assert_eq!(parse_fields("# comment"), Some(vec![]));
    }

    #[test]
    fn markdown_images_follow_authenticated_file_route_rules() {
        let base = "https://example.test/tools/dsh/";
        let url = markdown_image_url(
            base,
            Some("/work/guide/notes.md"),
            "images/中文%20图.png?size=2#detail",
        )
        .unwrap();
        assert_eq!(
            url,
            "https://example.test/tools/dsh/api/file?path=%2Fwork%2Fguide%2Fimages%2F%E4%B8%AD%E6%96%87%20%E5%9B%BE.png"
        );
        assert_eq!(
            markdown_image_url(base, Some("/work/guide/notes.md"), "../a.png").unwrap(),
            "https://example.test/tools/dsh/api/file?path=%2Fwork%2Fguide%2F..%2Fa.png"
        );
        assert!(markdown_image_url(base, None, "a.png").is_none());
        assert!(markdown_image_url(base, None, "/tmp/a.png").is_some());
        for destination in [
            "",
            "#figure",
            "?size=2",
            "//cdn.test/a.png",
            "\\\\server\\a.png",
            "file:///tmp/a.png",
            "javascript:alert(1)",
            "data:image/png;base64,AAAA",
            "https://example.test/a.png",
            "C:a.png",
            "%ZZ.png",
            "a%00.png",
        ] {
            assert_eq!(
                markdown_image_url(base, Some("/work/notes.md"), destination),
                None,
                "{destination}"
            );
        }
        assert_eq!(
            markdown_image_url(
                "https://example.test/tools/dsh/index.html",
                Some("/work/notes.md"),
                "a.png"
            ),
            Some("https://example.test/tools/dsh/api/file?path=%2Fwork%2Fa.png".into())
        );
    }
}
