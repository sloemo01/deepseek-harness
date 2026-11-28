//! File export naming, browser transfer token type, and native byte-or-resource requests.

use dsh_prelude::async_trait;

/// Browser transfer token type; original bytes stay with the application owner.
pub const FILE_DRAG_TOKEN_TYPE: &str = "application/x-dsh-file";

/// Opaque preparation identity, minted and resolved only by the desktop main process.
pub type FileDragHandle = String;
/// Caller-minted identity for cancelling a native preparation before it returns a handle.
pub type FileDragRequestId = String;

/// Caller-supplied export naming, shared by Web and Desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DragFileName {
    pub name: Option<String>,
    pub media_type: String,
    pub output_extension: Option<String>,
}

/// Native preparation copies bytes or asks the Host to authorize borrowing a resource.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Native file operations; no request accepts a raw renderer filesystem path.
#[async_trait]
pub trait DesktopFileDrag {
    /// Prepare bytes or a verifiable resource. `None` means the resource needs a byte copy.
    async fn prepare(
        &self,
        source: DesktopFileSource,
        request_id: FileDragRequestId,
    ) -> Option<FileDragHandle>;
    /// Cancel unfinished preparation and release its unused resources.
    fn cancel(&self, request_id: &FileDragRequestId);
    /// Start an OS drag; returns whether the OS accepted it.
    async fn start(&self, handle: FileDragHandle) -> bool;
    /// Release unused preparation.
    fn release(&self, handle: FileDragHandle);
}

fn mime_extensions(media_type: &str) -> Option<&'static [&'static str]> {
    mime_guess::get_mime_extensions_str(media_type)
}

fn sanitize_component(name: &str) -> String {
    let mut clean = String::new();
    for c in name.chars() {
        if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
            clean.push('_');
        } else {
            clean.push(c);
        }
    }
    let clean = clean
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' '])
        .to_string();
    if clean.is_empty() {
        "file".to_string()
    } else {
        clean
    }
}

fn sanitize_explicit_extension(extension: &str) -> String {
    extension
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect()
}

fn utf8_prefix(text: &str, mut bytes: usize) -> String {
    let mut result = String::new();
    for c in text.chars() {
        let len = c.len_utf8();
        if len > bytes {
            break;
        }
        result.push(c);
        bytes -= len;
    }
    result
}

fn windows_reserved(stem: &str) -> bool {
    let stem = stem.trim_end_matches(['.', ' ']);
    let upper = stem.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = upper.strip_prefix(prefix) {
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() && rest != "0" {
                return true;
            }
            // Superscript digits accepted by the oracle's device regexp.
            if matches!(rest, "¹" | "²" | "³") {
                return true;
            }
        }
    }
    false
}

/// Resolve one platform-safe export filename. Explicit suffix wins; compatible
/// suffixes survive. A known conflicting suffix is replaced from MIME; unknown
/// MIME never rejects a supplied name. The result is bounded to 255 UTF-8
/// bytes, preserving a suffix of at most 32 bytes without splitting Unicode.
pub fn resolve_drag_file_name(request: &DragFileName) -> String {
    let name = request.name.as_deref().unwrap_or("file");
    let mut clean = sanitize_component(name);
    let dot = clean.rfind('.');
    let suffix = dot.map_or("", |index| &clean[index + 1..]);
    let declared = request
        .media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let extensions = mime_extensions(&declared).unwrap_or(&[]);
    let preferred = extensions.first().copied();
    let explicit = request
        .output_extension
        .as_deref()
        .map(sanitize_explicit_extension)
        .filter(|value| !value.is_empty());
    let compatible = extensions
        .iter()
        .any(|extension| extension.eq_ignore_ascii_case(suffix));
    let extension = explicit.or_else(|| {
        if suffix.is_empty() || (preferred.is_some() && !compatible) {
            preferred.map(str::to_string)
        } else if suffix.is_empty() {
            None
        } else {
            Some(suffix.to_string())
        }
    });
    if let Some(extension) = extension.filter(|extension| !extension.is_empty()) {
        let stem = dot.map_or(clean.as_str(), |index| &clean[..index]);
        clean = format!("{stem}.{extension}");
    }
    let final_dot = clean.rfind('.');
    if windows_reserved(final_dot.map_or(clean.as_str(), |index| &clean[..index])) {
        clean = format!("_{clean}");
    }
    let tail = final_dot.map_or("", |index| &clean[index..]);
    let extension_tail = utf8_prefix(tail, 32);
    let stem = final_dot.map_or(clean.as_str(), |index| &clean[..index]);
    let stem_limit = 255usize.saturating_sub(extension_tail.len());
    format!("{}{}", utf8_prefix(stem, stem_limit), extension_tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(name: Option<&str>, media_type: &str, output_extension: Option<&str>) -> String {
        resolve_drag_file_name(&DragFileName {
            name: name.map(str::to_string),
            media_type: media_type.to_string(),
            output_extension: output_extension.map(str::to_string),
        })
    }

    #[test]
    fn oracle_examples_match() {
        assert_eq!(
            resolve(Some("photo.jpeg"), "image/jpeg", None),
            "photo.jpeg"
        );
        assert_eq!(
            resolve(Some("photo.JPEG"), "IMAGE/JPEG; charset=utf-8", None),
            "photo.JPEG"
        );
        assert_eq!(resolve(Some("报告"), "application/pdf", None), "报告.pdf");
        assert_eq!(resolve(None, "application/pdf", None), "file.pdf");
        assert_eq!(
            resolve(Some("report.png"), "application/pdf", None),
            "report.pdf"
        );
        assert_eq!(
            resolve(Some("report.pdf"), "application/pdf", Some(".bin")),
            "report.bin"
        );
        assert_eq!(
            resolve(Some("custom.asset"), "application/x-custom", None),
            "custom.asset"
        );
        assert_eq!(
            resolve(Some("custom"), "application/x-custom", None),
            "custom"
        );
        assert_eq!(resolve(Some("  .. "), "", None), "file");
        assert_eq!(
            resolve(Some("CON.pdf"), "application/pdf", None),
            "_CON.pdf"
        );
        assert_eq!(
            resolve(Some("../../report.pdf"), "application/pdf", None),
            "_.._report.pdf"
        );
    }

    #[test]
    fn bounds_without_cutting_extension_or_unicode() {
        let long = format!("{}.pdf", "a".repeat(500));
        assert_eq!(
            resolve(Some(&long), "application/pdf", None),
            format!("{}.pdf", "a".repeat(251))
        );
        let unicode = format!("{}.pdf", "😀".repeat(100));
        let output = resolve(Some(&unicode), "application/pdf", None);
        assert!(output.len() <= 255);
        assert!(output.ends_with(".pdf"));
    }
}
