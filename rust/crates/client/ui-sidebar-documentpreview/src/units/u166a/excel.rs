//! Spreadsheet format selection, literal delimited parsing, and decoder seams.
//!
//! CSV/TSV conversion is complete and browser-free. XLSX/XLS binary decoding is
//! a narrow documented facade: the oracle uses ExcelJS/SheetJS parser engines,
//! and replacing those engines with a partial hand parser would silently corrupt
//! formatting, dates, merges, formulas, or errors. Integrators must provide a
//! native decoder that preserves those semantics; this unit owns validation,
//! limits, ordering, and the exact delimited implementation.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

use crate::units::u164a::model::ExcelLimits;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExcelFormat {
    Xlsx,
    Xls,
    Csv,
    Tsv,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExcelErrorCode {
    Invalid,
    TooLarge,
    Timeout,
    Encoding,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExcelPreviewError {
    pub code: ExcelErrorCode,
    pub detail: Option<String>,
}

impl ExcelPreviewError {
    pub fn new(code: ExcelErrorCode) -> Self {
        Self { code, detail: None }
    }
}

impl std::fmt::Display for ExcelPreviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let code = match self.code {
            ExcelErrorCode::Invalid => "invalid",
            ExcelErrorCode::TooLarge => "tooLarge",
            ExcelErrorCode::Timeout => "timeout",
            ExcelErrorCode::Encoding => "encoding",
        };
        write!(f, "{code}")
    }
}

impl std::error::Error for ExcelPreviewError {}

/// Resolve a registered filename to its parser.
pub fn excel_format(path: &str) -> Result<ExcelFormat, ExcelPreviewError> {
    let suffix = path[path.rfind('.').map_or(0, |index| index + 1)..].to_lowercase();
    match suffix.as_str() {
        "xlsx" => Ok(ExcelFormat::Xlsx),
        "xls" => Ok(ExcelFormat::Xls),
        "csv" => Ok(ExcelFormat::Csv),
        "tsv" => Ok(ExcelFormat::Tsv),
        _ => Err(ExcelPreviewError::new(ExcelErrorCode::Invalid)),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplayCell {
    /// Formula including the leading `=` when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f: Option<String>,
    /// Saved scalar value; formulas are never recalculated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<Value>,
    /// Display text after number formatting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub m: Option<String>,
    /// FortuneSheet-compatible sparse type/alignment/style fields are retained
    /// verbatim by binary decoder implementations.
    #[serde(flatten)]
    pub style: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellPosition {
    pub r: usize,
    pub c: usize,
    pub v: DisplayCell,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PreviewSheet {
    pub id: String,
    pub name: String,
    pub order: usize,
    pub status: usize,
    pub hide: usize,
    pub row: usize,
    pub column: usize,
    pub celldata: Vec<CellPosition>,
    #[serde(default)]
    pub config: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub luckysheet_select_save: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NativeExcelPreview {
    pub sheets: Vec<PreviewSheet>,
    #[serde(rename = "missingResults")]
    pub missing_results: usize,
    #[serde(rename = "unsupportedFeatures")]
    pub unsupported_features: Vec<String>,
}

/// Retain an addressable A1 selection, including an A1 merge.
pub fn initial_selection(merge_rows: usize, merge_columns: usize) -> Value {
    serde_json::json!([{
        "row": [0, merge_rows.max(1) - 1],
        "column": [0, merge_columns.max(1) - 1],
        "row_focus": 0,
        "column_focus": 0,
    }])
}

/// Apply the display text and type metadata for one scalar cell. The full Excel
/// number-format language belongs to the binary decoder facade; literal text
/// (`@`) and the common numeric cases used by delimited previews are exact here.
pub fn format_cell(mut cell: DisplayCell, number_format: &str) -> DisplayCell {
    let numeric = cell.v.as_ref().is_some_and(Value::is_number);
    let boolean = cell.v.as_ref().is_some_and(Value::is_boolean);
    if !cell.style.contains_key("ht") {
        cell.style.insert(
            "ht".into(),
            Value::from(if numeric {
                2
            } else if boolean {
                0
            } else {
                1
            }),
        );
    }
    if !cell.style.contains_key("ct") {
        cell.style.insert(
            "ct".into(),
            serde_json::json!({
                "fa": number_format,
                "t": if numeric { "n" } else if boolean { "b" } else { "s" },
            }),
        );
    }
    let formatted = match cell.v.as_ref() {
        Some(Value::Number(number)) if number_format == "General" || number_format == "@" => {
            number.to_string()
        }
        Some(Value::Number(number)) if number_format.contains('%') => number
            .as_f64()
            .map(|value| format!("{}%", value * 100.0))
            .unwrap_or_default(),
        Some(value) => match value {
            Value::String(text) => text.clone(),
            Value::Bool(value) => value.to_string(),
            Value::Number(number) => number.to_string(),
            Value::Null => String::new(),
            other => other.to_string(),
        },
        None => String::new(),
    };
    cell.m = Some(formatted);
    cell
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

fn detect_encoding(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(&[0xff, 0xfe]) {
        Encoding::Utf16Le
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        Encoding::Utf16Be
    } else {
        Encoding::Utf8
    }
}

fn decode_spreadsheet_text(bytes: &[u8]) -> Result<String, ExcelPreviewError> {
    let encoding = detect_encoding(bytes);
    let mut text = match encoding {
        Encoding::Utf8 => String::from_utf8(bytes.to_vec())
            .map_err(|_| ExcelPreviewError::new(ExcelErrorCode::Encoding))?,
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let body = &bytes[2.min(bytes.len())..];
            if body.len() % 2 != 0 {
                return Err(ExcelPreviewError::new(ExcelErrorCode::Encoding));
            }
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| {
                    if encoding == Encoding::Utf16Be {
                        u16::from_be_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_le_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16(&units)
                .map_err(|_| ExcelPreviewError::new(ExcelErrorCode::Encoding))?
        }
    };
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

/// Parse delimited text with quoted separators/newlines and no type inference.
/// Broken quoting is invalid; CR, LF, and CRLF row endings are accepted.
pub fn parse_delimited_text(
    text: &str,
    delimiter: char,
) -> Result<Vec<Vec<String>>, ExcelPreviewError> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut at_field_start = true;
    let mut invalid = false;

    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    at_field_start = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        if c == '"' && at_field_start {
            quoted = true;
            at_field_start = false;
            continue;
        }
        if c == delimiter {
            row.push(std::mem::take(&mut field));
            at_field_start = true;
            continue;
        }
        if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            at_field_start = true;
            continue;
        }
        if c == '"' && !at_field_start {
            invalid = true;
        }
        field.push(c);
        at_field_start = false;
    }
    if quoted || invalid {
        return Err(ExcelPreviewError::new(ExcelErrorCode::Invalid));
    }
    // Text ending at EOF has a final field/row unless it ended exactly after a
    // row delimiter. Empty input has zero rows, matching Papa's step stream.
    if !field.is_empty() || !row.is_empty() || !at_field_start {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

/// Convert CSV/TSV bytes into one literal-text worksheet, enforcing the same
/// streaming rectangular-area cap as the oracle.
pub fn convert_delimited(
    bytes: &[u8],
    format: ExcelFormat,
    limits: ExcelLimits,
) -> Result<NativeExcelPreview, ExcelPreviewError> {
    if bytes.len() > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelErrorCode::TooLarge));
    }
    if !matches!(format, ExcelFormat::Csv | ExcelFormat::Tsv) {
        return Err(ExcelPreviewError::new(ExcelErrorCode::Invalid));
    }
    let text = decode_spreadsheet_text(bytes)?;
    let delimiter = if format == ExcelFormat::Csv {
        ','
    } else {
        '\t'
    };
    let rows = parse_delimited_text(&text, delimiter)?;
    let mut column = 1usize;
    let mut celldata = Vec::new();
    for (row_index, fields) in rows.iter().enumerate() {
        column = column.max(fields.len());
        if (row_index + 1) * column > limits.max_cells {
            return Err(ExcelPreviewError::new(ExcelErrorCode::TooLarge));
        }
        for (column_index, value) in fields.iter().enumerate() {
            let mut cell = DisplayCell {
                v: Some(Value::String(value.clone())),
                ..DisplayCell::default()
            };
            cell = format_cell(cell, "@");
            celldata.push(CellPosition {
                r: row_index,
                c: column_index,
                v: cell,
            });
        }
    }
    let row = rows.len().max(1);
    let sheet = PreviewSheet {
        id: "1".into(),
        name: if format == ExcelFormat::Csv {
            "CSV".into()
        } else {
            "TSV".into()
        },
        order: 0,
        status: 1,
        hide: 0,
        row,
        column,
        celldata,
        config: BTreeMap::new(),
        luckysheet_select_save: Some(initial_selection(1, 1)),
    };
    Ok(NativeExcelPreview {
        sheets: vec![sheet],
        missing_results: 0,
        unsupported_features: vec![],
    })
}

/// Binary workbook decoder seam. Implementations must preserve saved formula
/// results without executing formulas, styles/layout/merges, epoch conversion,
/// visibility, unsupported-feature detection, allocation limits, and errors in
/// the oracle's categories.
pub trait SpreadsheetDecoder {
    fn convert(
        &mut self,
        bytes: &[u8],
        format: ExcelFormat,
        limits: ExcelLimits,
    ) -> Result<NativeExcelPreview, ExcelPreviewError>;
}

/// Convert spreadsheet bytes. Delimited formats are implemented locally;
/// XLSX/XLS require an injected faithful decoder rather than a fake fallback.
pub fn convert_excel<D: SpreadsheetDecoder>(
    bytes: &[u8],
    format: ExcelFormat,
    limits: ExcelLimits,
    decoder: Option<&mut D>,
) -> Result<NativeExcelPreview, ExcelPreviewError> {
    if bytes.len() > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelErrorCode::TooLarge));
    }
    match format {
        ExcelFormat::Csv | ExcelFormat::Tsv => convert_delimited(bytes, format, limits),
        ExcelFormat::Xlsx | ExcelFormat::Xls => match decoder {
            Some(decoder) => decoder.convert(bytes, format, limits),
            None => Err(ExcelPreviewError {
                code: ExcelErrorCode::Invalid,
                detail: Some(format!("no faithful {:?} decoder is registered", format)),
            }),
        },
    }
}

/// Shape validation performed by the parser worker before trusting a message.
pub fn valid_preview(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let missing = object.get("missingResults").and_then(Value::as_u64);
    let unsupported = object.get("unsupportedFeatures").and_then(Value::as_array);
    let sheets = object.get("sheets").and_then(Value::as_array);
    missing.is_some()
        && unsupported.is_some_and(|features| {
            features.iter().all(|feature| {
                matches!(
                    feature.as_str(),
                    Some("charts" | "images" | "shapes" | "conditionalFormatting")
                )
            })
        })
        && sheets.is_some_and(|sheets| {
            !sheets.is_empty()
                && sheets.iter().all(|sheet| {
                    sheet.get("name").is_some_and(Value::is_string)
                        && sheet.get("celldata").is_some_and(Value::is_array)
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> ExcelLimits {
        ExcelLimits {
            max_bytes: 16 * 1024 * 1024,
            max_cells: 250_000,
            timeout_ms: 15_000,
        }
    }

    fn cell<'a>(sheet: &'a PreviewSheet, r: usize, c: usize) -> &'a DisplayCell {
        &sheet
            .celldata
            .iter()
            .find(|cell| cell.r == r && cell.c == c)
            .unwrap()
            .v
    }

    #[test]
    fn format_resolution_is_case_insensitive_and_bounded() {
        assert_eq!(
            excel_format("/dir.name/sheet.XLSX").unwrap(),
            ExcelFormat::Xlsx
        );
        assert!(excel_format("file.xlsm").is_err());
        assert_eq!(
            convert_delimited(
                &[b'a', b'b'],
                ExcelFormat::Csv,
                ExcelLimits {
                    max_bytes: 1,
                    ..limits()
                }
            )
            .unwrap_err()
            .code,
            ExcelErrorCode::TooLarge
        );
    }

    #[test]
    fn delimited_values_are_literal_and_ragged() {
        let text = "编号,说明,值\r\n00123,\"中文,字段\n第二行 \"\"引号\"\"\",\"=SUM(1,2)\"\r\n2024-03-01,,TRUE,99999999999999999999\r\nshort\r\n\r\n";
        let result = convert_delimited(text.as_bytes(), ExcelFormat::Csv, limits()).unwrap();
        let sheet = &result.sheets[0];
        assert_eq!(sheet.column, 4);
        assert_eq!(cell(sheet, 1, 0).v, Some(Value::String("00123".into())));
        assert_eq!(
            cell(sheet, 1, 1).v,
            Some(Value::String("中文,字段\n第二行 \"引号\"".into()))
        );
        assert_eq!(cell(sheet, 1, 2).v, Some(Value::String("=SUM(1,2)".into())));
        assert_eq!(cell(sheet, 1, 2).f, None);
        assert_eq!(
            cell(sheet, 2, 3).v,
            Some(Value::String("99999999999999999999".into()))
        );
        assert!(sheet.row > 4);
        assert_eq!(result.missing_results, 0);
    }

    #[test]
    fn delimited_edge_failures_match_codes() {
        assert!(convert_delimited(b"", ExcelFormat::Csv, limits()).is_ok());
        assert_eq!(
            convert_delimited(&[0xff], ExcelFormat::Csv, limits())
                .unwrap_err()
                .code,
            ExcelErrorCode::Encoding
        );
        assert_eq!(
            convert_delimited(&[0xff, 0xfe, 1], ExcelFormat::Csv, limits())
                .unwrap_err()
                .code,
            ExcelErrorCode::Encoding
        );
        assert_eq!(
            convert_delimited(b"a,\"unclosed", ExcelFormat::Csv, limits())
                .unwrap_err()
                .code,
            ExcelErrorCode::Invalid
        );
        assert_eq!(
            convert_delimited(
                b"a,b\nc,d",
                ExcelFormat::Csv,
                ExcelLimits {
                    max_cells: 3,
                    ..limits()
                }
            )
            .unwrap_err()
            .code,
            ExcelErrorCode::TooLarge
        );
        assert!(
            convert_delimited(
                b"a,b\nc,d",
                ExcelFormat::Csv,
                ExcelLimits {
                    max_cells: 4,
                    ..limits()
                }
            )
            .is_ok()
        );
    }

    #[test]
    fn bom_marked_utf16_decodes_without_type_inference() {
        let text = "\u{feff}名称,编号\n中文,001";
        let mut units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let result = convert_delimited(&units, ExcelFormat::Csv, limits()).unwrap();
        assert_eq!(
            cell(&result.sheets[0], 0, 0).v,
            Some(Value::String("名称".into()))
        );
        units.swap(0, 1);
    }

    #[test]
    fn preview_validation_is_strict() {
        let valid = serde_json::json!({
            "sheets": [{"name": "CSV", "celldata": []}],
            "missingResults": 0,
            "unsupportedFeatures": ["charts"]
        });
        assert!(valid_preview(&valid));
        assert!(!valid_preview(
            &serde_json::json!({"sheets": [], "missingResults": 0, "unsupportedFeatures": []})
        ));
    }
}
