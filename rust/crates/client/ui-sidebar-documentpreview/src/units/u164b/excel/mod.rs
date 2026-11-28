//! Spreadsheet parsers and FortuneSheet-compatible preview data.

pub mod delimited;
pub mod model;
pub mod xls;
pub mod xlsx;
pub mod xlsx_archive;
pub mod xml;
pub mod zip;

pub use delimited::*;
pub use model::*;
pub use xls::*;
pub use xlsx::*;
pub use xlsx_archive::*;

use model::{ExcelFailureCode, ExcelFormat, ExcelLimits, ExcelPreview, ExcelPreviewError};

/// Decode spreadsheet bytes without recalculating saved formulas.
pub fn convert_excel(
    bytes: &[u8],
    format: ExcelFormat,
    limits: ExcelLimits,
) -> Result<ExcelPreview, ExcelPreviewError> {
    if bytes.len() > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
    }
    match format {
        ExcelFormat::Xlsx => xlsx::convert_xlsx(bytes, limits),
        ExcelFormat::Xls => xls::convert_xls(bytes, limits),
        ExcelFormat::Csv | ExcelFormat::Tsv => delimited::convert_delimited(bytes, format, limits),
    }
}
