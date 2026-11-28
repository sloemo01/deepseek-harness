//! Platform-neutral Markdown preview behavior: frontmatter, local image URL
//! resolution, and parsing delegated to the shared native Markdown model.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u164a::document::{is_absolute_workspace_path, path_parts_of};

pub use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, parse as parse_markdown};

/// Frontmatter source between delimiters and the Markdown body after it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct FrontmatterSplit {
    pub source: String,
    pub body: String,
}

fn line_end_width(text: &str, start: usize) -> usize {
    if text[start..].starts_with("\r\n") {
        2
    } else {
        1
    }
}

fn delimiter_line(line: &str, closing: bool) -> bool {
    let bare = line.trim_end_matches(['\r', '\n']);
    let valid = if closing {
        bare.starts_with("---") || bare.starts_with("...")
    } else {
        bare.starts_with("---")
    };
    valid
        && bare[..3].chars().all(|c| c == '-' || c == '.')
        && bare[3..].chars().all(|c| c == ' ' || c == '\t')
}

/// Split leading YAML frontmatter without parsing its YAML. Only an opening
/// `---` on the first line after an optional BOM counts; the first closing
/// `---` or `...` line ends the block, and an unterminated block is not
/// frontmatter.
pub fn split_frontmatter(text: &str) -> Option<FrontmatterSplit> {
    let bom = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let rest = &text[bom..];
    let first_newline = rest.find('\n')?;
    let first_line = &rest[..=first_newline];
    if !delimiter_line(first_line, false) {
        return None;
    }
    let mut cursor = bom + first_line.len();
    let content_start = cursor;
    while cursor < text.len() {
        let newline = text[cursor..].find('\n').map(|i| cursor + i);
        let (line_end, next) = match newline {
            Some(index) => (index + 1, index + 1),
            None => (text.len(), text.len()),
        };
        let line = &text[cursor..line_end];
        if delimiter_line(line, true) {
            let mut source_end = cursor;
            if source_end >= content_start + 2
                && text[source_end - 2..source_end].starts_with("\r\n")
            {
                source_end -= 2;
            } else if source_end > content_start && text.as_bytes()[source_end - 1] == b'\n' {
                source_end -= 1;
            }
            return Some(FrontmatterSplit {
                source: text[content_start..source_end].to_owned(),
                body: text[next..].to_owned(),
            });
        }
        if newline.is_none() {
            break;
        }
        cursor = next;
    }
    None
}

/// One top-level frontmatter field; `block` marks collection or alias values.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct FrontmatterField {
    pub key: String,
    pub value: String,
    pub block: bool,
}

fn yaml_scalar_text(raw: &str) -> String {
    let value = raw.trim();
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        value[1..value.len() - 1]
            .replace("\\n", "\n")
            .replace("''", "'")
    } else {
        value.to_owned()
    }
}

/// Resolve simple top-level YAML mapping fields. Invalid or non-mapping YAML
/// returns `None`; an empty document returns an empty vector. Collection
/// values retain their authored block text.
pub fn parse_frontmatter_fields(source: &str) -> Option<Vec<FrontmatterField>> {
    if source.trim().is_empty() {
        return Some(Vec::new());
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut fields = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            index += 1;
            continue;
        }
        if line.starts_with([' ', '\t']) || line.starts_with('-') {
            return None;
        }
        let colon = line.find(':')?;
        let key = yaml_scalar_text(&line[..colon]);
        if key.is_empty() {
            return None;
        }
        let inline = line[colon + 1..].trim();
        if !inline.is_empty() && !inline.starts_with('#') {
            fields.push(FrontmatterField {
                key,
                value: yaml_scalar_text(inline).trim_end().to_owned(),
                block: matches!(&inline[..1], "[" | "{"),
            });
            index += 1;
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let mut block = Vec::new();
        index += 1;
        while index < lines.len() {
            let child = lines[index];
            if !child.trim().is_empty() {
                let child_indent = child.len() - child.trim_start().len();
                if child_indent <= indent && !child.starts_with([' ', '\t']) {
                    break;
                }
            }
            block.push(child);
            index += 1;
        }
        if block.is_empty() {
            fields.push(FrontmatterField {
                key,
                value: String::new(),
                block: false,
            });
        } else {
            let minimum_indent = block
                .iter()
                .filter(|line| !line.trim().is_empty())
                .map(|line| line.len() - line.trim_start().len())
                .min()
                .unwrap_or(0);
            let value = block
                .iter()
                .map(|line| line.get(minimum_indent..).unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n")
                .trim_end()
                .to_owned();
            fields.push(FrontmatterField {
                key,
                value,
                block: true,
            });
        }
    }
    Some(fields)
}

fn encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for &byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 15) as usize] as char);
        }
    }
    out
}

fn decode_uri_component(input: &str) -> Option<String> {
    crate::units::u164a::document::decode_uri_component(input)
}

fn join_url(base: &str, relative: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{relative}")
    } else {
        let cut = base.rfind('/').map_or(0, |i| i + 1);
        format!("{}{relative}", &base[..cut])
    }
}

/// Address a decoded absolute file path through the authenticated file route.
pub fn file_media_url(base: &str, path: &str) -> Option<String> {
    if !(base.starts_with("http://")
        || base.starts_with("https://")
        || base.starts_with("dsh-app://app/"))
        || !is_absolute_workspace_path(path)
        || path.starts_with("//")
        || path.starts_with("\\\\")
        || path.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
    {
        return None;
    }
    Some(join_url(
        base,
        &format!("api/file?path={}", encode_uri_component(path)),
    ))
}

/// Build a file URL, resolving relative Markdown image destinations beside the
/// previewed file. Scheme URLs other than Windows drives are not local files.
pub fn markdown_image_url(
    base: &str,
    document_path: Option<&str>,
    destination: &str,
) -> Option<String> {
    let suffix = destination.find(['?', '#']).unwrap_or(destination.len());
    let mut path = decode_uri_component(&destination[..suffix])?;
    if path.is_empty() {
        return None;
    }
    let windows_drive = path.len() >= 3
        && path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1] == b':'
        && matches!(path.as_bytes()[2], b'/' | b'\\');
    if !windows_drive {
        let bytes = path.as_bytes();
        if bytes.first().is_some_and(|b| b.is_ascii_alphabetic()) {
            if let Some(scheme_end) = bytes.iter().position(|&b| b == b':') {
                let valid_scheme = scheme_end > 0
                    && bytes[..scheme_end].iter().enumerate().all(|(index, b)| {
                        b.is_ascii_alphanumeric() || (index > 0 && matches!(b, b'+' | b'-' | b'.'))
                    });
                if valid_scheme {
                    return None;
                }
            }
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
    fn splits_empty_and_closed_frontmatter() {
        assert_eq!(
            split_frontmatter("---\ntitle: Hi\n---\n# Body"),
            Some(FrontmatterSplit {
                source: "title: Hi".into(),
                body: "# Body".into(),
            })
        );
        assert_eq!(
            split_frontmatter("\u{feff}---\n...\nbody"),
            Some(FrontmatterSplit {
                source: String::new(),
                body: "body".into(),
            })
        );
        assert!(split_frontmatter("x\n---\na\n---\n").is_none());
        assert!(split_frontmatter("---\nunterminated").is_none());
    }

    #[test]
    fn parses_mapping_fields_and_verbatim_blocks() {
        let fields = parse_frontmatter_fields("title: Demo\ntags:\n  - a\n  - b\nempty:").unwrap();
        assert_eq!(fields[0].value, "Demo");
        assert!(fields[1].block);
        assert_eq!(fields[1].value, "- a\n- b");
        assert_eq!(fields[2].value, "");
        assert!(parse_frontmatter_fields("- not-a-map").is_none());
    }

    #[test]
    fn resolves_local_images_and_rejects_remote_or_malformed_destinations() {
        assert_eq!(
            markdown_image_url(
                "https://dsh.local/app/",
                Some("/w/docs/page.md"),
                "img/a%20b.png?x#y"
            ),
            Some("https://dsh.local/app/api/file?path=%2Fw%2Fdocs%2Fimg%2Fa%20b.png".into())
        );
        assert!(
            markdown_image_url("https://dsh.local/", Some("/w/a.md"), "https://x/y.png").is_none()
        );
        assert!(markdown_image_url("https://dsh.local/", None, "relative.png").is_none());
        assert!(markdown_image_url("https://dsh.local/", Some("/w/a.md"), "%E0%A4%A").is_none());
    }
}
