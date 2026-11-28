//! Model-facing Office tool contracts and validation.
//!
//! Implements the stable externally visible parts of
//! `packages/document/tool-office`: exact result text, argument/family
//! validation, typed failure codes, tool schema vocabulary, and render-bound
//! checks. Execution is deliberately delegated to an injected native
//! `OfficeKit` implementation rather than duplicated here.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

pub const OUTPUT_FORMATS: [&str; 10] = [
    "pdf", "docx", "odt", "txt", "xlsx", "ods", "csv", "pptx", "odp", "html",
];
pub const RECALCULATION_FORMATS: [&str; 3] = ["xlsx", "ods", "csv"];
pub const OFFICE_TOOL_NAMES: [&str; 3] = ["office_render", "office_convert", "office_recalculate"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeFamily {
    Word,
    Excel,
    PowerPoint,
    Pdf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OfficeToolErrorCode {
    OfficeUnavailable,
    OfficeBusy,
    OfficeInputTooLarge,
    OfficeOutputTooLarge,
    OfficeInvalidDocument,
    OfficeUnsupportedFormat,
    OfficeInvalidRequest,
    OfficeInvalidOutput,
    OfficeTimeout,
    OfficeSourceChanged,
    OfficeConversionFailed,
    OfficeAttachmentFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeToolError {
    pub code: OfficeToolErrorCode,
    pub message: String,
}
impl OfficeToolError {
    pub fn new(code: OfficeToolErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl Display for OfficeToolError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}
impl Error for OfficeToolError {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficeRenderArgs {
    pub input: String,
    pub pages: Option<Vec<u32>>,
    pub sheet: Option<String>,
    pub range: Option<String>,
    pub dpi: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficeConvertArgs {
    pub input: String,
    pub format: String,
    pub sheet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficeRecalculateArgs {
    pub input: String,
    pub format: String,
}

fn args_error(message: impl Into<String>) -> OfficeToolError {
    OfficeToolError::new(OfficeToolErrorCode::OfficeInvalidRequest, message)
}

pub fn extension_of(path: &str) -> Option<String> {
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
}

/// Classify an input by extension and reject unsupported combinations exactly
/// as the model-facing argument validation does.
pub fn input_family(operation: &str, input: &str) -> Result<OfficeFamily, OfficeToolError> {
    let extension = extension_of(input).unwrap_or_default();
    let family = match extension.as_str() {
        "doc" | "docx" | "odt" => OfficeFamily::Word,
        "xls" | "xlsx" | "ods" => OfficeFamily::Excel,
        "ppt" | "pptx" | "odp" => OfficeFamily::PowerPoint,
        "pdf" => OfficeFamily::Pdf,
        _ => {
            return Err(args_error(format!(
                "cannot {operation} \"{input}\": expected doc, docx, odt, xls, xlsx, ods, ppt, pptx, odp, or pdf"
            )));
        }
    };
    if operation != "render" && family == OfficeFamily::Pdf {
        return Err(args_error(format!(
            "cannot {operation} \"{input}\": PDF input is render-only"
        )));
    }
    if operation == "recalculate" && family != OfficeFamily::Excel {
        return Err(args_error(format!(
            "cannot recalculate \"{input}\": expected an xls, xlsx, or ods workbook"
        )));
    }
    Ok(family)
}

/// Check render selection: positive distinct pages, valid dpi, and spreadsheet
/// range coupling.
pub fn check_render_arguments(
    args: &OfficeRenderArgs,
    family: OfficeFamily,
) -> Result<(), OfficeToolError> {
    if let Some(dpi) = args.dpi {
        if !(24..=600).contains(&dpi) {
            return Err(args_error("dpi must be an integer from 24 to 600"));
        }
    }
    if let Some(pages) = &args.pages {
        let unique: BTreeSet<_> = pages.iter().collect();
        if pages.is_empty() || unique.len() != pages.len() || pages.contains(&0) {
            return Err(args_error(
                "pages must be distinct positive one-based pages or slides",
            ));
        }
    }
    if family == OfficeFamily::Pdf || family != OfficeFamily::Excel {
        if args.sheet.is_some() || args.range.is_some() {
            return Err(args_error(
                "sheet and range apply only to workbook rendering",
            ));
        }
    }
    if family != OfficeFamily::Pdf && args.pages.is_some() {
        return Err(args_error(
            "pages apply only to document, presentation, and PDF rendering",
        ));
    }
    if args.range.is_some() && args.sheet.is_none() {
        return Err(args_error("range requires sheet"));
    }
    if args.sheet.as_deref().is_some_and(str::is_empty) {
        return Err(args_error("sheet must be an exact worksheet name"));
    }
    Ok(())
}

/// Check conversion format and worksheet selection against the input family.
pub fn check_conversion_arguments(
    args: &OfficeConvertArgs,
    family: OfficeFamily,
) -> Result<(), OfficeToolError> {
    let accepted: &[&str] = match family {
        OfficeFamily::Word => &["pdf", "docx", "odt", "txt"],
        OfficeFamily::Excel => &["pdf", "xlsx", "ods", "csv"],
        OfficeFamily::PowerPoint => &["pdf", "pptx", "odp"],
        OfficeFamily::Pdf => &[],
    };
    if !accepted.contains(&args.format.as_str()) {
        return Err(args_error(format!(
            "cannot convert \"{}\" to {}: this file converts to {}",
            args.input,
            args.format,
            accepted.join(", ")
        )));
    }
    if args.sheet.is_some() && args.format != "csv" {
        return Err(args_error("sheet applies only to CSV conversion"));
    }
    if args.sheet.as_deref().is_some_and(str::is_empty) {
        return Err(args_error("sheet must be an exact worksheet name"));
    }
    Ok(())
}

/// Reject undeclared model-supplied parameter names before execution.
pub fn check_parameter_names(
    tool: &str,
    args: &Map<String, Value>,
    allowed: &[&str],
) -> Result<(), OfficeToolError> {
    for key in args.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(args_error(format!(
                "{tool} does not accept parameter \"{key}\""
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeRenderedImage {
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub original_dimensions: Option<Dimensions>,
    pub media_type: String,
    pub page: Option<u32>,
    pub sheet: Option<String>,
    pub range: Option<String>,
    pub attachment_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficeRenderValue {
    pub operation: String,
    pub path: String,
    pub page_count: u32,
    pub dpi: u32,
    pub images: Vec<OfficeRenderedImage>,
    pub missing_fonts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficeFileValue {
    pub operation: String,
    pub path: String,
    pub file: String,
    pub format: String,
    pub bytes: u64,
    pub page_count: Option<u32>,
    pub missing_fonts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ContentBlock {
    Text { text: String },
    Image { attachment: Value },
}

fn fonts_line(missing_fonts: &[String]) -> String {
    if missing_fonts.is_empty() {
        String::new()
    } else {
        format!(
            "\nFonts not installed and substituted: {}.",
            missing_fonts.join(", ")
        )
    }
}

fn image_location(image: &OfficeRenderedImage) -> String {
    if let Some(page) = image.page {
        return format!("Page {page}");
    }
    let Some(sheet) = &image.sheet else {
        return "Image".into();
    };
    match &image.range {
        Some(range) => format!("Sheet \"{sheet}\" {range}"),
        None => format!("Sheet \"{sheet}\""),
    }
}

/// Project a render into the exact model-facing summary, labels, and image blocks.
pub fn render_images_content(value: &OfficeRenderValue) -> Vec<ContentBlock> {
    let count = value.images.len();
    let plural = if count == 1 { "" } else { "s" };
    let mut blocks = vec![ContentBlock::Text {
        text: format!(
            "Rendered {count} image{plural} of {} ({} in the document) at {} DPI.{}",
            value.path,
            value.page_count,
            value.dpi,
            fonts_line(&value.missing_fonts)
        ),
    }];
    for image in &value.images {
        blocks.push(ContentBlock::Text {
            text: format!(
                "{}: {}x{} px",
                image_location(image),
                image.width,
                image.height
            ),
        });
        blocks.push(ContentBlock::Image {
            attachment: serde_json::json!({
                "attachmentId": image.attachment_id,
                "mediaType": image.media_type,
                "bytes": image.bytes,
                "width": image.width,
                "height": image.height,
                "originalDimensions": image.original_dimensions,
            }),
        });
    }
    blocks
}

/// Project conversion/recalculation into the exact temporary-file instruction.
pub fn render_file_content(value: &OfficeFileValue) -> Vec<ContentBlock> {
    let verb = if value.operation == "convert" {
        "Converted"
    } else {
        "Recalculated"
    };
    let pages = value.page_count.map_or(String::new(), |count| {
        format!(", {count} page{}", if count == 1 { "" } else { "s" })
    });
    vec![ContentBlock::Text {
        text: format!(
            "{verb} {} to {} ({} bytes{pages}): {}\nCopy this temporary file to its destination with the shell now; it may be deleted after a retention period or to free space, and is deleted when this conversation ends.{}",
            value.path,
            value.format,
            value.bytes,
            value.file,
            fonts_line(&value.missing_fonts)
        ),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conversion_formats_follow_input_family() {
        let args = OfficeConvertArgs {
            input: "a.docx".into(),
            format: "csv".into(),
            sheet: None,
        };
        let err = check_conversion_arguments(&args, OfficeFamily::Word).unwrap_err();
        assert!(err.message.contains("pdf, docx, odt, txt"));
    }

    #[test]
    fn render_text_is_stable() {
        let value = OfficeFileValue {
            operation: "convert".into(),
            path: "/a.docx".into(),
            file: "/tmp/a.pdf".into(),
            format: "pdf".into(),
            bytes: 42,
            page_count: Some(1),
            missing_fonts: vec![],
        };
        let ContentBlock::Text { text } = &render_file_content(&value)[0] else {
            panic!()
        };
        assert!(text.starts_with("Converted /a.docx to pdf (42 bytes, 1 page): /tmp/a.pdf"));
    }

    #[test]
    fn parameter_names_fail_loud() {
        let object = json!({"input":"x","surprise":1})
            .as_object()
            .unwrap()
            .clone();
        assert!(check_parameter_names("office_render", &object, &["input"]).is_err());
    }
}
