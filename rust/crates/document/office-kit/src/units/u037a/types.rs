//! Authorized Office input and complete outputs of the shared converter.

use std::fmt::Debug;
use std::sync::Arc;

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u037a::cancel::CancellationToken;
use crate::units::u037a::errors::OfficeKitError;
use crate::units::u037a::identity::{OfficeKitGeneration, OfficeKitKey, OfficeSourceKey};

/// Binary Office and Office Open XML formats accepted by PDF previews.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeExtension {
    Doc,
    Docx,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
}

impl OfficeExtension {
    /// Exact lowercase extension spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Xls => "xls",
            Self::Xlsx => "xlsx",
            Self::Ppt => "ppt",
            Self::Pptx => "pptx",
        }
    }
}

/// Foreground previews and explicit QA precede speculative background conversion.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeKitPriority {
    Foreground,
    Background,
}

/// Owned bytes and actual read version returned by a deferred source read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OfficeSourceRead {
    pub bytes: Vec<u8>,
    pub version: String,
}

/// Deferred bounded source reader. The callback must not capture already-buffered production input.
pub type OfficeSourceReader = Arc<
    dyn Fn(CancellationToken, u64) -> BoxFuture<'static, Result<OfficeSourceRead, OfficeKitError>>
        + Send
        + Sync,
>;

/// Authorized source metadata and its deferred bounded read.
#[derive(Clone)]
pub struct OfficeKitSource {
    pub key: OfficeSourceKey,
    pub version: String,
    /// Authorized stat size; omission reserves the provider's entire input limit.
    pub bytes: Option<u64>,
    reader: OfficeSourceReader,
}

impl OfficeKitSource {
    /// Construct authorized metadata with its deferred bounded read.
    pub fn new(
        key: OfficeSourceKey,
        version: impl Into<String>,
        bytes: Option<u64>,
        reader: OfficeSourceReader,
    ) -> Self {
        Self {
            key,
            version: version.into(),
            bytes,
            reader,
        }
    }

    /// Read at most `max_bytes` plus one overflow-sentinel byte after provider admission.
    pub async fn read(
        &self,
        signal: CancellationToken,
        max_bytes: u64,
    ) -> Result<OfficeSourceRead, OfficeKitError> {
        (self.reader)(signal, max_bytes).await
    }
}

impl Debug for OfficeKitSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfficeKitSource")
            .field("key", &self.key)
            .field("version", &self.version)
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

/// Source authorization and metadata lookup must finish before submitting a request.
#[derive(Clone, Debug)]
pub struct OfficeKitRequest {
    pub extension: OfficeExtension,
    pub priority: OfficeKitPriority,
    pub source: OfficeKitSource,
}

/// Office and OpenDocument inputs accepted by format conversion.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeDocumentExtension {
    Doc,
    Docx,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
    Odt,
    Ods,
    Odp,
}

impl OfficeDocumentExtension {
    /// Exact lowercase extension spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Xls => "xls",
            Self::Xlsx => "xlsx",
            Self::Ppt => "ppt",
            Self::Pptx => "pptx",
            Self::Odt => "odt",
            Self::Ods => "ods",
            Self::Odp => "odp",
        }
    }
}

/// Office, OpenDocument, and PDF inputs accepted by image rendering.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeImageInputExtension {
    Doc,
    Docx,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
    Odt,
    Ods,
    Odp,
    Pdf,
}

impl OfficeImageInputExtension {
    /// Exact lowercase extension spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Xls => "xls",
            Self::Xlsx => "xlsx",
            Self::Ppt => "ppt",
            Self::Pptx => "pptx",
            Self::Odt => "odt",
            Self::Ods => "ods",
            Self::Odp => "odp",
            Self::Pdf => "pdf",
        }
    }
}

/// Workbook inputs accepted by recalculation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeWorkbookExtension {
    Xls,
    Xlsx,
    Ods,
}

impl OfficeWorkbookExtension {
    /// Exact lowercase extension spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Xls => "xls",
            Self::Xlsx => "xlsx",
            Self::Ods => "ods",
        }
    }
}

/// Format-conversion outputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeConversionFormat {
    Pdf,
    Docx,
    Odt,
    Txt,
    Xlsx,
    Ods,
    Csv,
    Pptx,
    Odp,
}

impl OfficeConversionFormat {
    /// Exact lowercase format spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Odt => "odt",
            Self::Txt => "txt",
            Self::Xlsx => "xlsx",
            Self::Ods => "ods",
            Self::Csv => "csv",
            Self::Pptx => "pptx",
            Self::Odp => "odp",
        }
    }
}

/// Recalculated workbook outputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum OfficeRecalculationFormat {
    Xlsx,
    Ods,
}

impl OfficeRecalculationFormat {
    /// Exact lowercase format spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Xlsx => "xlsx",
            Self::Ods => "ods",
        }
    }
}

/// Render selected pages, slides, or worksheet areas of one document as PNG images.
#[derive(Clone, Debug)]
pub struct OfficeImagesRequest {
    pub extension: OfficeImageInputExtension,
    pub source: OfficeKitSource,
    /// Distinct one-based pages or slides; omission renders every page.
    pub pages: Option<Vec<u32>>,
    /// Exact worksheet name; omission renders each visible worksheet's data area.
    pub sheet: Option<String>,
    /// A1 rectangle inside `sheet`.
    pub range: Option<String>,
    /// Raster resolution from 24 to 600; omission uses the engine default.
    pub dpi: Option<u32>,
    pub max_images: u64,
    pub max_pixels: u64,
    pub max_dimension: u64,
    pub max_bytes: u64,
}

/// One rendered PNG and the document location it shows.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OfficeImage {
    /// Caller-owned PNG bytes.
    pub png: Vec<u8>,
    pub width: u64,
    pub height: u64,
    /// One-based page or slide; absent for worksheet areas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// Worksheet name for worksheet areas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// A1 rectangle for worksheet areas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

/// Successful image rendering.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OfficeImagesResult {
    /// Images in document order.
    pub images: Vec<OfficeImage>,
    /// Pages, slides, or visible worksheets in the document.
    pub page_count: u64,
    /// Raster resolution used.
    pub dpi: u32,
    /// Requested OOXML font families unavailable to this rendering.
    pub missing_fonts: Vec<String>,
}

/// Owner and file name of a converted or recalculated output saved in the output store.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OfficeOutputTarget {
    pub owner: String,
    /// File name without directories, including the output extension.
    pub name: String,
}

/// Convert one document to the format named by `format`.
#[derive(Clone, Debug)]
pub struct OfficeConversionRequest {
    pub extension: OfficeDocumentExtension,
    pub format: OfficeConversionFormat,
    /// Exact worksheet name; accepted only for CSV output.
    pub sheet: Option<String>,
    pub source: OfficeKitSource,
    pub output: OfficeOutputTarget,
}

/// Recalculate every formula of one workbook and save it with refreshed cached results.
#[derive(Clone, Debug)]
pub struct OfficeRecalculationRequest {
    pub extension: OfficeWorkbookExtension,
    pub format: OfficeRecalculationFormat,
    pub source: OfficeKitSource,
    pub output: OfficeOutputTarget,
}

/// Successful conversion or recalculation saved in the output store.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OfficeFileResult {
    /// Absolute Host path of the saved file.
    pub path: String,
    /// Complete file bytes, bounded by `maxOutputBytes`.
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_count: Option<u64>,
    /// Requested OOXML font families unavailable to this operation.
    pub missing_fonts: Vec<String>,
}

/// Successful conversion.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OfficeKitResult {
    /// Caller-owned complete PDF, valid after provider disposal.
    pub pdf: Vec<u8>,
    /// Requested OOXML font families unavailable to this conversion.
    pub missing_fonts: Vec<String>,
    pub cache_key: OfficeKitKey,
    pub generation: OfficeKitGeneration,
}

/// PDF content carries the original Office file's identity and multipart-transferred bytes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RenderedDocumentBytes {
    pub absolute_path: String,
    pub version: String,
    pub offset: u64,
    pub eof: bool,
    pub bytes: u64,
    pub data: Vec<u8>,
    pub missing_fonts: Vec<String>,
    pub generation: OfficeKitGeneration,
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json;

    use super::{OfficeConversionFormat, OfficeDocumentExtension, OfficeExtension};

    #[test]
    fn wire_names_are_lowercase_extensions() {
        assert_eq!(
            serde_json::to_string(&OfficeExtension::Docx).unwrap(),
            "\"docx\""
        );
        assert_eq!(
            serde_json::to_string(&OfficeDocumentExtension::Odp).unwrap(),
            "\"odp\""
        );
        assert_eq!(OfficeConversionFormat::Csv.as_str(), "csv");
    }
}
