//! Spreadsheet model, format selection, errors, and CSV/TSV conversion.
//!
//! The data shape intentionally uses JSON objects for FortuneSheet cells and
//! configuration because those objects are an external renderer schema rather
//! than a closed document-preview type.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};

/// Browser spreadsheet parser and dense cell allocation limits.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ExcelLimits {
    pub max_bytes: u64,
    pub max_cells: u64,
    pub timeout_ms: u64,
}

pub const EXCEL_DEFAULTS: ExcelLimits = ExcelLimits {
    max_bytes: 16 * 1024 * 1024,
    max_cells: 250_000,
    timeout_ms: 15_000,
};

/// Content categories reported in stable order when XLSX preview omits them.
pub const EXCEL_UNSUPPORTED_FEATURES: [&str; 4] =
    ["charts", "images", "shapes", "conditionalFormatting"];

/// Locale-independent spreadsheet parser failure categories.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum ExcelErrorCode {
    #[serde(rename = "invalid")]
    Invalid,
    #[serde(rename = "tooLarge")]
    TooLarge,
    #[serde(rename = "timeout")]
    Timeout,
    #[serde(rename = "encoding")]
    Encoding,
}

impl ExcelErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::TooLarge => "tooLarge",
            Self::Timeout => "timeout",
            Self::Encoding => "encoding",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ExcelPreviewError {
    pub code: ExcelErrorCode,
    pub message: String,
}

impl ExcelPreviewError {
    pub fn new(code: ExcelErrorCode) -> Self {
        Self {
            message: code.as_str().to_owned(),
            code,
        }
    }
}

impl std::fmt::Display for ExcelPreviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExcelPreviewError {}

/// File formats admitted by the spreadsheet preview.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum ExcelFormat {
    Xlsx,
    Xls,
    Csv,
    Tsv,
}

impl ExcelFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Xlsx => "xlsx",
            Self::Xls => "xls",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
        }
    }
}

/// Resolve a registered filename to its parser.
pub fn excel_format(path: &str) -> Result<ExcelFormat, ExcelPreviewError> {
    let suffix = path[path.rfind('.').map_or(0, |i| i + 1)..].to_lowercase();
    match suffix.as_str() {
        "xlsx" => Ok(ExcelFormat::Xlsx),
        "xls" => Ok(ExcelFormat::Xls),
        "csv" => Ok(ExcelFormat::Csv),
        "tsv" => Ok(ExcelFormat::Tsv),
        _ => Err(ExcelPreviewError::new(ExcelErrorCode::Invalid)),
    }
}

/// Initial rectangular selection, expanded across an A1 merge.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ExcelSelection {
    pub row: [u32; 2],
    pub column: [u32; 2],
    pub row_focus: u32,
    pub column_focus: u32,
}

/// Read the `0_0` merge from a FortuneSheet configuration JSON object.
pub fn initial_selection(config: &Value) -> Vec<ExcelSelection> {
    let merge = config.get("merge").and_then(|merge| merge.get("0_0"));
    let rs = merge
        .and_then(|merge| merge.get("rs"))
        .and_then(Value::as_u64)
        .unwrap_or(1) as u32;
    let cs = merge
        .and_then(|merge| merge.get("cs"))
        .and_then(Value::as_u64)
        .unwrap_or(1) as u32;
    vec![ExcelSelection {
        row: [0, rs - 1],
        column: [0, cs - 1],
        row_focus: 0,
        column_focus: 0,
    }]
}

fn object() -> Map<String, Value> {
    Map::new()
}

fn number_to_plain_string(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        let mut text = format!("{value}");
        if text.contains('.') {
            while text.ends_with('0') {
                text.pop();
            }
            if text.ends_with('.') {
                text.pop();
            }
        }
        text
    }
}

fn grouped_integer(value: &str) -> String {
    let negative = value.starts_with('-');
    let digits = value.trim_start_matches('-');
    let mut groups = Vec::new();
    let mut rest = digits;
    while rest.len() > 3 {
        let split = rest.len() - 3;
        groups.push(rest[split..].to_owned());
        rest = &rest[..split];
    }
    groups.push(rest.to_owned());
    groups.reverse();
    format!("{}{}", if negative { "-" } else { "" }, groups.join(","))
}

fn excel_serial_to_ymd(serial: f64) -> Option<(i32, u32, u32, u32, u32)> {
    // Excel's serial epoch is 1899-12-30 in the 1900 date system. Leap-second
    // correctness is intentionally irrelevant because workbook serials are civil dates.
    let days = serial.floor() as i64;
    let fraction = serial - days as f64;
    let seconds = (fraction * 86_400.0).round() as u32;
    let epoch_days = days + (-25569); // serial day to Unix epoch day offset
    let z = epoch_days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    Some((
        year as i32,
        month as u32,
        day as u32,
        seconds / 3600,
        (seconds / 60) % 60,
    ))
}

fn looks_like_date_format(format: &str) -> bool {
    let lower = format.to_lowercase();
    (lower.contains('y') || lower.contains('d'))
        && lower.contains('m')
        && !lower.contains("red")
        && !lower.contains('0')
}

/// Format the common display-number forms consumed by workbook fixtures. The
/// fallback is the numeric value in ordinary non-exponent notation; formulas
/// are never evaluated.
pub fn format_number(number_format: &str, value: f64) -> String {
    let format = number_format.trim();
    if looks_like_date_format(format) {
        if let Some((year, month, day, hour, minute)) = excel_serial_to_ymd(value) {
            let lower = format.to_lowercase();
            if lower.contains("hh") {
                return format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}");
            }
            return format!("{year:04}-{month:02}-{day:02}");
        }
    }
    if let Some(percent) = format.strip_suffix('%') {
        let decimals = percent
            .split('.')
            .nth(1)
            .map(|part| part.chars().filter(|&c| c == '0' || c == '#').count())
            .unwrap_or(0);
        return format!("{:.*}%", decimals, value * 100.0);
    }
    if format.contains(',') {
        let decimals = format
            .split('.')
            .nth(1)
            .map(|part| part.chars().filter(|&c| c == '0' || c == '#').count())
            .unwrap_or(0);
        if decimals == 0 {
            return grouped_integer(&format!("{value:.0}"));
        }
        let fixed = format!("{value:.decimals$}");
        let mut parts = fixed.splitn(2, '.');
        let integer = grouped_integer(parts.next().unwrap_or("0"));
        return format!("{integer}.{}", parts.next().unwrap_or(""));
    }
    if let Some((_, fraction)) = format.split_once('.') {
        let decimals = fraction.chars().filter(|&c| c == '0' || c == '#').count();
        if decimals > 0 {
            return format!("{value:.decimals$}");
        }
    }
    number_to_plain_string(value)
}

/// Apply number formatting and default alignment without evaluating formulas.
pub fn format_cell(mut cell: Map<String, Value>, number_format: &str) -> Map<String, Value> {
    let value_type = match cell.get("v") {
        Some(Value::Number(_)) => "n",
        Some(Value::Bool(_)) => "b",
        _ => "s",
    };
    if !cell.contains_key("ht") {
        cell.insert(
            "ht".into(),
            json!(match value_type {
                "n" => 2,
                "b" => 0,
                _ => 1,
            }),
        );
    }
    if !cell.contains_key("ct") {
        cell.insert("ct".into(), json!({"fa": number_format, "t": value_type}));
    }
    let formatted = match cell.get("v") {
        Some(Value::Number(number)) => number
            .as_f64()
            .map(|value| format_number(number_format, value))
            .unwrap_or_default(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(value) => value.to_string(),
        None => String::new(),
    };
    cell.insert("m".into(), Value::String(formatted));
    cell
}

/// One dense-cell entry in FortuneSheet's display data.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ExcelCellData {
    pub r: u32,
    pub c: u32,
    pub v: Value,
}

/// Worksheet data used by the native spreadsheet presentation adapter.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ExcelSheet {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub status: u32,
    pub hide: u32,
    pub row: u32,
    pub column: u32,
    pub config: Value,
    pub celldata: Vec<ExcelCellData>,
    pub luckysheet_select_save: Vec<ExcelSelection>,
    #[serde(default)]
    pub show_grid_lines: Option<bool>,
}

/// Preview data, missing formula results, and omitted workbook features.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ExcelPreview {
    pub sheets: Vec<ExcelSheet>,
    pub missing_results: u64,
    pub unsupported_features: Vec<String>,
}

/// Validate a parser worker's wire shape before trusting it. This intentionally
/// checks only the boundary contract the TypeScript worker checks; detailed
/// cell schema ownership remains with the converter.
pub fn valid_preview(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let missing = object
        .get("missingResults")
        .and_then(Value::as_u64)
        .is_some();
    let features = object
        .get("unsupportedFeatures")
        .and_then(Value::as_array)
        .is_some_and(|features| {
            features.iter().all(|feature| {
                feature
                    .as_str()
                    .is_some_and(|feature| EXCEL_UNSUPPORTED_FEATURES.contains(&feature))
            })
        });
    let sheets = object
        .get("sheets")
        .and_then(Value::as_array)
        .is_some_and(|sheets| {
            !sheets.is_empty()
                && sheets.iter().all(|sheet| {
                    sheet.get("name").is_some_and(Value::is_string)
                        && sheet.get("celldata").is_some_and(Value::is_array)
                })
        });
    missing && features && sheets
}

/// Decode UTF-8 or BOM-marked UTF-16, rejecting malformed input like fatal
/// `TextDecoder`.
pub fn decode_spreadsheet_text(bytes: &[u8]) -> Result<String, ExcelPreviewError> {
    if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
        if bytes.len() % 2 == 1 {
            return Err(ExcelPreviewError::new(ExcelErrorCode::Encoding));
        }
        let units = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        return String::from_utf16(&units)
            .map_err(|_| ExcelPreviewError::new(ExcelErrorCode::Encoding));
    }
    if bytes.len() >= 2 && bytes[0] == 0xfe && bytes[1] == 0xff {
        if bytes.len() % 2 == 1 {
            return Err(ExcelPreviewError::new(ExcelErrorCode::Encoding));
        }
        let units = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        return String::from_utf16(&units)
            .map_err(|_| ExcelPreviewError::new(ExcelErrorCode::Encoding));
    }
    if bytes.len() == 1 && bytes[0] == 0xff {
        return Err(ExcelPreviewError::new(ExcelErrorCode::Encoding));
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| ExcelPreviewError::new(ExcelErrorCode::Encoding))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_owned())
}

fn parse_delimited_rows(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, ()> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut after_quote = false;
    let mut chars = text.chars().peekable();
    let mut saw_anything = false;
    while let Some(ch) = chars.next() {
        saw_anything = true;
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    after_quote = true;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        if after_quote {
            if ch == delimiter {
                row.push(std::mem::take(&mut field));
                after_quote = false;
            } else if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                after_quote = false;
            } else if ch == '\n' {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                after_quote = false;
            } else if ch.is_whitespace() {
                // Papaparse permits whitespace after a closing quote before the separator.
            } else {
                return Err(());
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => quoted = true,
            c if c == delimiter => row.push(std::mem::take(&mut field)),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(ch),
        }
    }
    if quoted || after_quote {
        return Err(());
    }
    if saw_anything && (!field.is_empty() || !row.is_empty()) {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

/// Parse delimited UTF-8 or BOM-marked UTF-16 without type inference.
pub fn convert_delimited(
    bytes: &[u8],
    format: ExcelFormat,
    limits: ExcelLimits,
) -> Result<ExcelPreview, ExcelPreviewError> {
    if !matches!(format, ExcelFormat::Csv | ExcelFormat::Tsv) {
        return Err(ExcelPreviewError::new(ExcelErrorCode::Invalid));
    }
    let text = decode_spreadsheet_text(bytes)?;
    let delimiter = if format == ExcelFormat::Csv {
        ','
    } else {
        '\t'
    };
    let rows = parse_delimited_rows(&text, delimiter)
        .map_err(|_| ExcelPreviewError::new(ExcelErrorCode::Invalid))?;
    let mut celldata = Vec::new();
    let mut row_count = 0u64;
    let mut column_count = 1u64;
    for (row_index, row) in rows.iter().enumerate() {
        row_count += 1;
        column_count = column_count.max(row.len() as u64);
        if row_count * column_count > limits.max_cells {
            return Err(ExcelPreviewError::new(ExcelErrorCode::TooLarge));
        }
        for (column_index, value) in row.iter().enumerate() {
            let mut cell = Map::new();
            cell.insert("v".into(), Value::String(value.clone()));
            celldata.push(ExcelCellData {
                r: row_index as u32,
                c: column_index as u32,
                v: Value::Object(format_cell(cell, "@")),
            });
        }
    }
    let config = json!({});
    Ok(ExcelPreview {
        sheets: vec![ExcelSheet {
            id: "1".into(),
            name: format.as_str().to_uppercase(),
            order: 0,
            status: 1,
            hide: 0,
            row: row_count.max(1) as u32,
            column: column_count as u32,
            celldata,
            config: config.clone(),
            luckysheet_select_save: initial_selection(&config),
            show_grid_lines: None,
        }],
        missing_results: 0,
        unsupported_features: Vec::new(),
    })
}

/// Convert bytes by format. Delimited formats are fully native. XLSX/XLS
/// container decoding is reported as invalid until the archive adapters land;
/// callers receive the same typed failure category rather than a panic.
pub fn convert_excel(
    bytes: &[u8],
    format: ExcelFormat,
    limits: ExcelLimits,
) -> Result<ExcelPreview, ExcelPreviewError> {
    if bytes.len() as u64 > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelErrorCode::TooLarge));
    }
    match format {
        ExcelFormat::Csv | ExcelFormat::Tsv => convert_delimited(bytes, format, limits),
        ExcelFormat::Xlsx => super::xlsx::convert_xlsx(bytes, limits),
        // `.xls` is the binary BIFF/OLE2 format, not OOXML. No BIFF reader is
        // available to this locked workspace crate yet; rejecting it as invalid
        // is explicit rather than misidentifying the container.
        ExcelFormat::Xls => Err(ExcelPreviewError::new(ExcelErrorCode::Invalid)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: ExcelLimits = ExcelLimits {
        max_bytes: 1024,
        max_cells: 100,
        timeout_ms: 1000,
    };

    fn cell<'a>(sheet: &'a ExcelSheet, r: u32, c: u32) -> &'a Value {
        &sheet
            .celldata
            .iter()
            .find(|cell| cell.r == r && cell.c == c)
            .unwrap()
            .v
    }

    #[test]
    fn format_selection_accepts_only_registered_suffixes() {
        assert_eq!(
            excel_format("/dir.name/sheet.CSV").unwrap(),
            ExcelFormat::Csv
        );
        assert!(excel_format("file.xlsm").is_err());
    }

    #[test]
    fn delimited_fields_remain_literal_and_preserve_ragged_shape() {
        let text = "编号,说明,值\r\n00123,\"中文,字段\n第二行 \"\"引号\"\"\",\"=SUM(1,2)\"\r\n2024-03-01,,TRUE,99999999999999999999\r\nshort\r\n\r\n";
        let result = convert_delimited(text.as_bytes(), ExcelFormat::Csv, LIMITS).unwrap();
        let sheet = &result.sheets[0];
        assert_eq!(sheet.column, 4);
        assert_eq!(sheet.row, 5);
        assert_eq!(cell(sheet, 1, 0)["v"], "00123");
        assert_eq!(cell(sheet, 1, 1)["v"], "中文,字段\n第二行 \"引号\"");
        assert_eq!(cell(sheet, 1, 2)["v"], "=SUM(1,2)");
        assert!(cell(sheet, 1, 2).get("f").is_none());
        assert_eq!(cell(sheet, 2, 3)["v"], "99999999999999999999");
    }

    #[test]
    fn bom_marked_utf16_is_decoded_and_invalid_input_is_encoding() {
        let mut units: Vec<u16> = "\u{feff}名称,编号\n中文,001".encode_utf16().collect();
        // encode_utf16 includes the U+FEFF scalar; this is the LE byte form Papa/TextDecoder accepts.
        let bytes = units
            .drain(..)
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let result = convert_delimited(&bytes, ExcelFormat::Csv, LIMITS).unwrap();
        assert_eq!(cell(&result.sheets[0], 0, 0)["v"], "名称");
        assert_eq!(
            convert_delimited(&[0xff], ExcelFormat::Csv, LIMITS)
                .unwrap_err()
                .code,
            ExcelErrorCode::Encoding
        );
    }

    #[test]
    fn broken_quoting_and_area_are_typed_failures() {
        assert_eq!(
            convert_delimited(b"a,\"unclosed", ExcelFormat::Csv, LIMITS)
                .unwrap_err()
                .code,
            ExcelErrorCode::Invalid
        );
        let small = ExcelLimits {
            max_cells: 3,
            ..LIMITS
        };
        assert_eq!(
            convert_delimited(b"a,b\nc,d", ExcelFormat::Csv, small)
                .unwrap_err()
                .code,
            ExcelErrorCode::TooLarge
        );
    }

    #[test]
    fn common_number_formats_match_displayed_workbook_values() {
        assert_eq!(format_number("#,##0.00", 1234.5), "1,234.50");
        assert_eq!(format_number("0.0%", 0.25), "25.0%");
        assert_eq!(format_number("yyyy-mm-dd", 45_352.0), "2024-03-01");
    }

    #[test]
    fn a1_merge_expands_initial_selection() {
        let config = json!({"merge":{"0_0":{"r":0,"c":0,"rs":2,"cs":3}}});
        assert_eq!(
            initial_selection(&config),
            vec![ExcelSelection {
                row: [0, 1],
                column: [0, 2],
                row_focus: 0,
                column_focus: 0,
            }]
        );
    }

    #[test]
    fn worker_preview_validation_requires_safe_counts_features_and_nonempty_sheets() {
        assert!(valid_preview(&json!({
            "missingResults": 0,
            "unsupportedFeatures": ["charts"],
            "sheets": [{"name":"S","celldata":[]}]
        })));
        assert!(!valid_preview(
            &json!({"missingResults":0,"unsupportedFeatures":["evil"],"sheets":[{"name":"S","celldata":[]}]})
        ));
        assert!(!valid_preview(
            &json!({"missingResults":0,"unsupportedFeatures":[],"sheets":[]})
        ));
    }
}
