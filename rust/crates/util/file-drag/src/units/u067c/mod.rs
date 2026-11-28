//! File export naming, browser transfer token type, and native byte-or-resource
//! requests.

use serde::{Deserialize, Serialize};

/// Browser transfer token type; original bytes stay with the application owner.
pub const FILE_DRAG_TOKEN_TYPE: &str = "application/x-dsh-file";

/// Opaque preparation identity, minted and resolved only by the desktop main process.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileDragHandle(pub String);

/// Caller-minted identity for cancelling a native preparation before it returns a handle.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileDragRequestId(pub String);

/// Caller-supplied export naming, shared by Web and Desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragFileName {
    pub name: Option<String>,
    pub media_type: String,
    pub output_extension: Option<String>,
}

/// Native preparation copies bytes or asks the Host to authorize borrowing a resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DesktopFileSource {
    Bytes {
        name: Option<String>,
        media_type: String,
        output_extension: Option<String>,
        bytes: Vec<u8>,
    },
    Resource {
        name: Option<String>,
        media_type: String,
        output_extension: Option<String>,
        address: String,
        sha256: Option<String>,
        size: Option<u64>,
    },
}

impl DesktopFileSource {
    /// Naming fields shared by both source variants.
    pub fn file_name(&self) -> DragFileName {
        match self {
            Self::Bytes {
                name,
                media_type,
                output_extension,
                ..
            }
            | Self::Resource {
                name,
                media_type,
                output_extension,
                ..
            } => DragFileName {
                name: name.clone(),
                media_type: media_type.clone(),
                output_extension: output_extension.clone(),
            },
        }
    }
}

fn sanitize_explicit_extension(value: &str) -> String {
    value
        .trim_start_matches('.')
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .collect()
}

fn truncate_utf8_bytes(value: &str, mut bytes: usize) -> String {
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

fn compatible_extension(declared: &str, suffix: &str) -> bool {
    let suffix = format!(".{}", suffix.to_ascii_lowercase());
    mime_guess::get_mime_extensions_str(declared)
        .is_some_and(|extensions| extensions.iter().any(|extension| *extension == suffix))
}

fn preferred_extension(declared: &str) -> Option<&'static str> {
    mime_guess::get_mime_extensions_str(declared).and_then(|extensions| extensions.first().copied())
}

fn is_windows_reserved_name(clean: &str) -> bool {
    let stem = clean
        .split('.')
        .next()
        .unwrap_or(clean)
        .to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        || matches!(
            stem.as_str(),
            "com¹" | "com²" | "com³" | "lpt¹" | "lpt²" | "lpt³"
        )
}

/// Resolve one platform-safe export filename. Explicit suffix wins; compatible
/// suffixes survive. A known conflicting suffix is replaced from MIME; unknown
/// MIME never rejects a supplied name.
pub fn resolve_drag_file_name(request: &DragFileName) -> String {
    let name = request.name.as_deref().unwrap_or("file");
    let mut clean = name
        .chars()
        .map(|character| {
            if matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            ) || character.is_control()
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    while clean.starts_with(|character| matches!(character, '.' | ' ')) {
        clean.remove(0);
    }
    while clean.ends_with(|character| matches!(character, '.' | ' ')) {
        clean.pop();
    }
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
    let preferred = if declared.is_empty() {
        None
    } else {
        preferred_extension(&declared)
    };
    let explicit = request
        .output_extension
        .as_deref()
        .map(sanitize_explicit_extension)
        .filter(|extension| !extension.is_empty());
    let compatible =
        !suffix.is_empty() && !declared.is_empty() && compatible_extension(&declared, suffix);
    let extension = explicit.map_or_else(
        || {
            if suffix.is_empty() || (preferred.is_some() && !compatible) {
                preferred.map(str::to_owned)
            } else if suffix.is_empty() {
                None
            } else {
                Some(suffix.to_owned())
            }
        },
        Some,
    );

    if let Some(extension) = extension.filter(|extension| !extension.is_empty()) {
        let stem = dot.map_or(clean.as_str(), |index| &clean[..index]);
        clean = format!("{stem}.{extension}");
    }
    if is_windows_reserved_name(&clean) {
        clean.insert(0, '_');
    }

    let final_dot = clean.rfind('.');
    let tail = final_dot.map_or("", |index| &clean[index..]);
    let extension_tail = truncate_utf8_bytes(tail, 32);
    let stem_end = final_dot.unwrap_or(clean.len());
    let stem = &clean[..stem_end];
    let stem_budget = 255usize.saturating_sub(extension_tail.len());
    format!(
        "{}{}",
        truncate_utf8_bytes(stem, stem_budget),
        extension_tail
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        name: Option<&str>,
        media_type: &str,
        output_extension: Option<&str>,
    ) -> DragFileName {
        DragFileName {
            name: name.map(str::to_owned),
            media_type: media_type.to_owned(),
            output_extension: output_extension.map(str::to_owned),
        }
    }

    #[test]
    fn sanitizes_and_mime_corrects_names() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("a/b.txt"), "text/plain", None)),
            "a_b.txt"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("image.bin"), "image/png", None)),
            "image.png"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some(".."), "application/octet-stream", None)),
            "file"
        );
    }

    #[test]
    fn explicit_extension_wins() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("x.txt"), "text/plain", Some(".md"))),
            "x.md"
        );
    }

    #[test]
    fn windows_reserved_names_are_prefixed() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("CON.txt"), "text/plain", None)),
            "_CON.txt"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("lpt1"), "text/plain", None)),
            "_lpt1.txt"
        );
    }
}
