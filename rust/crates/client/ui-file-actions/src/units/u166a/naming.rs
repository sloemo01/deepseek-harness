//! Exact `mime@4.1.1` lookup behavior and util-file-drag export naming.

use crate::units::u166a::mime_types::MIME_TYPES;

fn extension_without_star(extension: &str) -> &str {
    extension.strip_prefix('*').unwrap_or(extension)
}

/// `mime.getType(path)`, including its basename and extension-less-path rules.
pub fn mime_type_for_path(path: &str) -> Option<&'static str> {
    let last_start = path.rfind(['/', '\\']).map_or(0, |index| index + 1);
    let last = path[last_start..].to_ascii_lowercase();
    let ext_start = last.rfind('.').map_or(0, |index| index + 1);
    let ext = &last[ext_start..];
    let has_path = last.len() < path.len();
    let has_dot = ext.len() + 1 < last.len();
    if !has_dot && has_path {
        return None;
    }
    for (mime_type, extensions) in MIME_TYPES {
        for extension in *extensions {
            if extension.starts_with('*') {
                continue;
            }
            if *extension == ext {
                return Some(mime_type);
            }
        }
    }
    None
}

fn type_entries(media_type: &str) -> Option<&'static [&'static str]> {
    let declared = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    MIME_TYPES
        .iter()
        .find(|(mime_type, _)| *mime_type == declared)
        .map(|(_, extensions)| *extensions)
}

/// `mime.getExtension(type)`: the first listed extension, even when starred.
pub fn preferred_extension(media_type: &str) -> Option<&'static str> {
    type_entries(media_type)?
        .first()
        .map(|extension| extension_without_star(extension))
}

/// Whether `suffix` is in `mime.getAllExtensions(type)`.
pub fn compatible_extension(media_type: &str, suffix: &str) -> bool {
    let suffix = suffix.to_ascii_lowercase();
    type_entries(media_type).is_some_and(|extensions| {
        extensions
            .iter()
            .any(|extension| extension_without_star(extension) == suffix)
    })
}

/// Caller export naming. Empty MIME defers to the loaded content type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DragFileName {
    pub name: Option<String>,
    pub media_type: String,
    pub output_extension: Option<String>,
}

fn truncate_utf8(value: &str, mut bytes: usize) -> String {
    let mut result = String::new();
    for character in value.chars() {
        let length = character.len_utf8();
        if length > bytes {
            break;
        }
        result.push(character);
        bytes -= length;
    }
    result
}

fn windows_reserved_stem(clean: &str) -> bool {
    let stem = clean.split('.').next().unwrap_or(clean).to_lowercase();
    matches!(
        stem.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "com¹"
            | "com²"
            | "com³"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
            | "lpt¹"
            | "lpt²"
            | "lpt³"
    )
}

/// Resolve one platform-safe export filename. Explicit suffix wins; compatible
/// suffixes survive. A known conflicting suffix is replaced from MIME; unknown
/// MIME never rejects a supplied name.
pub fn resolve_drag_file_name(request: &DragFileName) -> String {
    let name = request.name.as_deref().unwrap_or("file");
    let mut clean: String = name
        .chars()
        .map(|character| {
            if matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            ) || (character as u32) <= 0x1f
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    clean = clean
        .trim_matches(|character| character == '.' || character == ' ')
        .to_owned();
    if clean.is_empty() {
        clean.push_str("file");
    }

    let dot = clean.rfind('.');
    let suffix = dot.map_or("", |index| &clean[index + 1..]);
    let declared = request
        .media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let preferred = preferred_extension(&declared);
    let explicit = request.output_extension.as_deref().map(|value| {
        value
            .strip_prefix('.')
            .unwrap_or(value)
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
            .collect::<String>()
    });
    let compatible = compatible_extension(&declared, suffix);
    let extension = explicit.filter(|value| !value.is_empty()).map_or_else(
        || {
            if suffix.is_empty() || (preferred.is_some() && !compatible) {
                preferred.map(str::to_owned)
            } else {
                Some(suffix.to_owned())
            }
        },
        Some,
    );

    if let Some(extension) = extension.filter(|value| !value.is_empty()) {
        let stem = dot.map_or(clean.as_str(), |index| &clean[..index]);
        clean = format!("{stem}.{extension}");
    }
    if windows_reserved_stem(&clean) {
        clean = format!("_{clean}");
    }

    let final_dot = clean.rfind('.');
    let tail = final_dot.map_or("", |index| &clean[index..]);
    let extension_tail = truncate_utf8(tail, 32);
    let stem = final_dot.map_or(clean.as_str(), |index| &clean[..index]);
    let stem = truncate_utf8(stem, 255 - extension_tail.len());
    format!("{stem}{extension_tail}")
}

/// Keep compatible filename suffixes and repair known MIME conflicts without
/// changing bytes. This is the file-action oracle's `exportName`.
pub fn export_name(name: Option<&str>, media_type: &str) -> String {
    resolve_drag_file_name(&DragFileName {
        name: Some(name.unwrap_or("image").to_owned()),
        media_type: media_type.to_owned(),
        output_extension: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oracle_export_names() {
        let cases = [
            ("photo.jpeg", "image/jpeg", "photo.jpeg"),
            ("photo.PNG", "image/png; charset=binary", "photo.PNG"),
            ("photo.png", "image/webp", "photo.webp"),
            ("animation", "image/gif", "animation.gif"),
            ("drawing.custom", "application/x-custom", "drawing.custom"),
            ("CON.png", "image/png", "_CON.png"),
            ("../a:b.png", "image/png", "_a_b.png"),
            ("... ", "image/png", "file.png"),
        ];
        for (name, media_type, expected) in cases {
            assert_eq!(export_name(Some(name), media_type), expected);
        }
        assert_eq!(export_name(None, ""), "image");
        assert_eq!(export_name(None, "application/pdf"), "image.pdf");
    }

    #[test]
    fn bounds_multibyte_names_and_long_extensions() {
        for name in [
            format!("{}.png", "图".repeat(300)),
            format!("a.{}", "x".repeat(1000)),
        ] {
            assert!(export_name(Some(&name), "").len() <= 255);
        }
    }

    #[test]
    fn mime_lookup_matches_oracle_rules() {
        assert_eq!(mime_type_for_path("image.png"), Some("image/png"));
        assert_eq!(mime_type_for_path("IMAGE.JPEG"), Some("image/jpeg"));
        assert_eq!(mime_type_for_path("dir/no-extension"), None);
        assert_eq!(preferred_extension("image/jpeg"), Some("jpg"));
        assert!(compatible_extension("image/jpeg", "jpg"));
        assert!(compatible_extension("text/xml", "xml"));
    }
}
