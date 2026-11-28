//! File export naming, browser transfer token type, and native byte-or-resource
//! requests.

mod mime_data;

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

/// Browser transfer token type; original bytes stay with the application owner.
pub const FILE_DRAG_TOKEN_TYPE: &str = "application/x-dsh-file";

/// Opaque preparation identity, minted and resolved only by the desktop main process.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileDragHandle(pub String);

/// Caller-minted identity for cancelling a native preparation before it returns a handle.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileDragRequestId(pub String);

/// Caller-supplied export naming, shared by Web and Desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragFileName {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub media_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_extension: Option<String>,
}

/// Native preparation copies bytes or asks the Host to authorize borrowing a resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DesktopFileSource {
    Bytes {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "mediaType")]
        media_type: String,
        #[serde(rename = "outputExtension", skip_serializing_if = "Option::is_none")]
        output_extension: Option<String>,
        bytes: Vec<u8>,
    },
    Resource {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "mediaType")]
        media_type: String,
        #[serde(rename = "outputExtension", skip_serializing_if = "Option::is_none")]
        output_extension: Option<String>,
        address: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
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

/// Native file operations; no request accepts a raw renderer filesystem path.
///
/// The TypeScript surface is an object interface with `this: void` methods.
/// Rust represents the same capability seam as a trait so the desktop shell
/// can supply the native implementation without this shared package owning
/// process state.
#[async_trait(?Send)]
pub trait DesktopFileDrag {
    /// Prepare bytes or a verifiable resource.
    ///
    /// `request_id` is the cancellation identity. Returns a handle, or `None`
    /// when the resource needs a byte-copy fallback.
    async fn prepare(
        &self,
        source: DesktopFileSource,
        request_id: FileDragRequestId,
    ) -> Option<FileDragHandle>;

    /// Cancel unfinished preparation and release its unused resources.
    /// `request_id` is the caller-minted preparation identity.
    fn cancel(&self, request_id: FileDragRequestId);

    /// Start dragging the prepared file. Returns whether the OS accepted the drag.
    async fn start(&self, handle: FileDragHandle) -> bool;

    /// Release unused preparation; OS-delivered temporary files receive a
    /// bounded read grace period. `handle` is the prepared file identity.
    fn release(&self, handle: FileDragHandle);
}

fn sanitize_explicit_extension(value: &str) -> String {
    value
        .trim_start_matches('.')
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .collect()
}

fn js_trim(value: &str) -> &str {
    value.trim_matches(|character: char| {
        matches!(
            character,
            '\u{9}'..='\u{d}'
                | '\u{20}'
                | '\u{a0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
        )
    })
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

fn mime_extensions(declared: &str) -> Option<&'static mime_data::MimeExtensions> {
    mime_data::MIME_EXTENSIONS
        .binary_search_by(|(mime_type, _)| (*mime_type).cmp(declared))
        .ok()
        .map(|index| &mime_data::MIME_EXTENSIONS[index].1)
}

fn compatible_extension(declared: &str, suffix: &str) -> bool {
    let suffix = suffix.to_lowercase();
    mime_extensions(declared)
        .is_some_and(|extensions| extensions.all.iter().any(|extension| *extension == suffix))
}

fn preferred_extension(declared: &str) -> Option<&'static str> {
    mime_extensions(declared).map(|extensions| extensions.preferred)
}

fn is_windows_reserved_name(clean: &str) -> bool {
    let stem = clean.split('.').next().unwrap_or(clean).to_lowercase();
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
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\u{0}'..='\u{1f}'
            ) {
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
    let declared = request.media_type.split(';').next().unwrap_or("");
    let declared = js_trim(declared).to_lowercase();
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
    fn matches_typescript_name_resolution_cases() {
        let cases = [
            (Some("photo.jpeg"), "image/jpeg", None, "photo.jpeg"),
            (
                Some("photo.JPEG"),
                "IMAGE/JPEG; charset=utf-8",
                None,
                "photo.JPEG",
            ),
            (Some("报告"), "application/pdf", None, "报告.pdf"),
            (None, "application/pdf", None, "file.pdf"),
            (Some("report.png"), "application/pdf", None, "report.pdf"),
            (
                Some("report.pdf"),
                "application/pdf",
                Some(".bin"),
                "report.bin",
            ),
            (Some("report"), "application/pdf", Some("bin"), "report.bin"),
            (
                Some("custom.asset"),
                "application/x-custom",
                None,
                "custom.asset",
            ),
            (Some("custom"), "application/x-custom", None, "custom"),
            (Some("  .. "), "", None, "file"),
            (Some("CON.pdf"), "application/pdf", None, "_CON.pdf"),
            (
                Some("../../report.pdf"),
                "application/pdf",
                None,
                "_.._report.pdf",
            ),
        ];
        for (name, media_type, output_extension, expected) in cases {
            assert_eq!(
                resolve_drag_file_name(&request(name, media_type, output_extension)),
                expected,
                "name={name:?} media_type={media_type:?} output_extension={output_extension:?}"
            );
        }
    }

    #[test]
    fn uses_mime_package_preferred_extensions_and_compatibility() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "image/jpeg", None)),
            "x.jpg"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "text/plain", None)),
            "x.txt"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "text/x-asm", None)),
            "x.s"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x.S"), "text/x-asm", None)),
            "x.S"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("image.bin"), "image/png", None)),
            "image.png"
        );
    }

    #[test]
    fn sanitizes_only_typescript_control_characters() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("a\u{1f}b"), "application/x-custom", None)),
            "a_b"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("a\u{7f}b"), "application/x-custom", None)),
            "a\u{7f}b"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("a\u{85}b"), "application/x-custom", None)),
            "a\u{85}b"
        );
    }

    #[test]
    fn trims_ecmascript_media_type_space() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "\u{feff} text/plain \u{feff}", None)),
            "x.txt"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "\u{a0}text/plain\u{a0}", None)),
            "x.txt"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "\u{85}text/plain\u{85}", None)),
            "x"
        );
    }

    #[test]
    fn explicit_extension_wins_after_typescript_sanitization() {
        assert_eq!(
            resolve_drag_file_name(&request(Some("x.txt"), "text/plain", Some(".md"))),
            "x.md"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x"), "text/plain", Some("é.md"))),
            "x.md"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x.txt"), "text/plain", Some(".."))),
            "x.txt"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("x.txt"), "text/plain", Some(".A_B-9"))),
            "x.A_B-9"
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
        assert_eq!(
            resolve_drag_file_name(&request(Some("com¹.pdf"), "application/pdf", None)),
            "_com¹.pdf"
        );
        assert_eq!(
            resolve_drag_file_name(&request(Some("com⁴.pdf"), "application/pdf", None)),
            "com⁴.pdf"
        );
    }

    #[test]
    fn bounds_names_by_utf8_bytes_without_splitting_characters() {
        assert_eq!(
            resolve_drag_file_name(&request(
                Some(&format!("{}.pdf", "a".repeat(500))),
                "application/pdf",
                None
            )),
            format!("{}.pdf", "a".repeat(251))
        );
        for name in ["图".repeat(90), "😀".repeat(100)] {
            let output = resolve_drag_file_name(&request(
                Some(&format!("{name}.pdf")),
                "application/pdf",
                None,
            ));
            assert!(output.len() <= 255);
            assert!(output.ends_with(".pdf"));
        }
    }

    #[test]
    fn serde_uses_typescript_camel_case_shapes() {
        let naming = DragFileName {
            name: None,
            media_type: "text/plain".to_owned(),
            output_extension: None,
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(&naming).unwrap(),
            dsh_prelude::serde_json::json!({ "mediaType": "text/plain" })
        );

        let source = DesktopFileSource::Bytes {
            name: Some("report".to_owned()),
            media_type: "application/pdf".to_owned(),
            output_extension: None,
            bytes: vec![1, 2],
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(&source).unwrap(),
            dsh_prelude::serde_json::json!({
                "kind": "bytes",
                "name": "report",
                "mediaType": "application/pdf",
                "bytes": [1, 2]
            })
        );

        let decoded: DesktopFileSource =
            dsh_prelude::serde_json::from_value(dsh_prelude::serde_json::json!({
                "kind": "resource",
                "mediaType": "application/pdf",
                "address": "dsh-resource://file/report.pdf",
                "sha256": null,
                "size": 12
            }))
            .unwrap();
        assert_eq!(
            decoded,
            DesktopFileSource::Resource {
                name: None,
                media_type: "application/pdf".to_owned(),
                output_extension: None,
                address: "dsh-resource://file/report.pdf".to_owned(),
                sha256: None,
                size: Some(12),
            }
        );
    }
}
