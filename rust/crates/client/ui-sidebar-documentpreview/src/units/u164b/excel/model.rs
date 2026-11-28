//! Shared spreadsheet display data, limits, formatting, and failure categories.

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub use crate::units::u164a::model::ExcelLimits;

/// Locale-independent spreadsheet parser failure categories.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExcelFailureCode {
    Invalid,
    TooLarge,
    Timeout,
    Encoding,
}

impl ExcelFailureCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::TooLarge => "tooLarge",
            Self::Timeout => "timeout",
            Self::Encoding => "encoding",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExcelPreviewError {
    pub code: ExcelFailureCode,
    pub message: String,
}

impl ExcelPreviewError {
    pub fn new(code: ExcelFailureCode) -> Self {
        Self {
            message: code.as_str().to_owned(),
            code,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: ExcelFailureCode::Invalid,
            message: message.into(),
        }
    }
}

impl Display for ExcelPreviewError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExcelPreviewError {}

/// Content categories reported in stable order when XLSX preview omits them.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub enum ExcelUnsupportedFeature {
    Charts,
    Images,
    Shapes,
    ConditionalFormatting,
}

impl ExcelUnsupportedFeature {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Charts => "charts",
            Self::Images => "images",
            Self::Shapes => "shapes",
            Self::ConditionalFormatting => "conditionalFormatting",
        }
    }
}

pub const EXCEL_UNSUPPORTED_FEATURES: &[ExcelUnsupportedFeature] = &[
    ExcelUnsupportedFeature::Charts,
    ExcelUnsupportedFeature::Images,
    ExcelUnsupportedFeature::Shapes,
    ExcelUnsupportedFeature::ConditionalFormatting,
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct MergeRange {
    pub r: usize,
    pub c: usize,
    pub rs: usize,
    pub cs: usize,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct MergeReference {
    pub r: usize,
    pub c: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cs: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct RichTextSegment {
    pub v: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bl: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub it: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cl: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub un: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fs: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fc: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct CellContentType {
    pub fa: String,
    pub t: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub s: Option<Vec<RichTextSegment>>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct BorderEdge {
    pub style: u8,
    pub color: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct BorderValue {
    pub row_index: usize,
    pub col_index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub t: Option<BorderEdge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<BorderEdge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub l: Option<BorderEdge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r: Option<BorderEdge>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct BorderInfo {
    pub range_type: String,
    pub value: BorderValue,
}

/// One FortuneSheet-compatible display cell. Scalar values keep their JSON
/// representation because spreadsheet numbers, booleans, strings, errors and
/// rich text are externally visible exactly as distinct types.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct Cell {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub m: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ct: Option<CellContentType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc: Option<MergeReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bl: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub it: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cl: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub un: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fs: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ht: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vt: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tb: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tr: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CellData {
    pub r: usize,
    pub c: usize,
    pub v: Cell,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct SheetConfig {
    pub merge: BTreeMap<String, MergeRange>,
    pub rowlen: BTreeMap<usize, f64>,
    pub columnlen: BTreeMap<usize, f64>,
    pub rowhidden: BTreeMap<usize, u8>,
    pub colhidden: BTreeMap<usize, u8>,
    pub border_info: Vec<BorderInfo>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Selection {
    pub row: [usize; 2],
    pub column: [usize; 2],
    pub row_focus: usize,
    pub column_focus: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct FrozenRange {
    pub row_focus: i32,
    pub column_focus: i32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Frozen {
    #[serde(rename = "type")]
    pub kind: String,
    pub range: FrozenRange,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Sheet {
    pub id: String,
    pub name: String,
    pub order: usize,
    pub status: u8,
    pub hide: u8,
    pub row: usize,
    pub column: usize,
    #[serde(default)]
    pub config: SheetConfig,
    #[serde(default)]
    pub celldata: Vec<CellData>,
    #[serde(default = "default_true")]
    pub show_grid_lines: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_row_height: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_col_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Frozen>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub luckysheet_select_save: Option<Vec<Selection>>,
}

fn default_true() -> bool {
    true
}

/// Preview data, missing formula results, and detected content that is not displayed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExcelPreview {
    pub sheets: Vec<Sheet>,
    pub missing_results: usize,
    pub unsupported_features: Vec<ExcelUnsupportedFeature>,
}

/// Retain an addressable A1 selection, including an A1 merge.
pub fn initial_selection(config: &SheetConfig) -> Vec<Selection> {
    let merge = config.merge.get("0_0");
    vec![Selection {
        row: [0, merge.map_or(1, |merge| merge.rs).saturating_sub(1)],
        column: [0, merge.map_or(1, |merge| merge.cs).saturating_sub(1)],
        row_focus: 0,
        column_focus: 0,
    }]
}

fn scalar_kind(value: Option<&Value>) -> (&'static str, u8) {
    match value {
        Some(Value::Number(_)) => ("n", 2),
        Some(Value::Bool(_)) => ("b", 0),
        _ => ("s", 1),
    }
}

/// Apply number formatting and default alignment without evaluating formulas.
pub fn format_cell(mut cell: Cell, number_format: &str) -> Cell {
    let (kind, alignment) = scalar_kind(cell.v.as_ref());
    if cell.ht.is_none() {
        cell.ht = Some(alignment);
    }
    if cell.ct.is_none() {
        cell.ct = Some(CellContentType {
            fa: number_format.to_owned(),
            t: kind.to_owned(),
            s: None,
        });
    }
    let formatted = match cell.v.as_ref() {
        Some(Value::Number(number)) => number
            .as_f64()
            .map(|value| format_number(number_format, value)),
        Some(Value::Bool(value)) => Some(if *value {
            "TRUE".into()
        } else {
            "FALSE".into()
        }),
        Some(Value::String(value)) => Some(value.clone()),
        Some(other) => Some(other.to_string()),
        None => None,
    };
    cell.m = Some(formatted.unwrap_or_default());
    cell
}

/// The subset of Excel number formats displayed by the preview. General,
/// literals, percentages, thousands separators and date serials are exact;
/// unknown Excel-specific format codes deliberately retain the unformatted value.
pub fn format_number(format: &str, value: f64) -> String {
    let clean = format.split(';').next().unwrap_or(format).trim();
    if clean.eq_ignore_ascii_case("general") || clean.is_empty() {
        return general_number(value);
    }
    if clean == "@" {
        return general_number(value);
    }
    let lower = clean.to_lowercase();
    if lower.contains('y') && lower.contains('d') {
        return format_date_serial(lower.as_str(), value).unwrap_or_else(|| general_number(value));
    }
    if clean.contains('%') {
        let decimals = clean
            .split('.')
            .nth(1)
            .map(|tail| tail.chars().take_while(|c| *c == '0' || *c == '#').count())
            .unwrap_or(0);
        return format!("{:.*}%", decimals, value * 100.0);
    }
    if clean.contains('.') {
        let decimals = clean
            .split('.')
            .nth(1)
            .map(|tail| tail.chars().take_while(|c| *c == '0' || *c == '#').count())
            .unwrap_or(0);
        let grouped = clean.contains(',');
        let magnitude = format!("{:.*}", decimals, value.abs());
        let magnitude = if grouped {
            group_integer_part(&magnitude)
        } else {
            magnitude
        };
        return if value < 0.0 {
            format!("-{magnitude}")
        } else {
            magnitude
        };
    }
    if clean.contains(',') {
        return group_integer_part(&general_number(value));
    }
    general_number(value)
}

fn general_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        format!("{value:.0}")
    } else {
        let mut text = format!("{value:.15}");
        while text.contains('.') && text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        text
    }
}

fn group_integer_part(value: &str) -> String {
    let (integer, fraction) = value.split_once('.').unwrap_or((value, ""));
    let negative = integer.starts_with('-');
    let digits = integer.trim_start_matches('-');
    let mut grouped = String::new();
    for (index, character) in digits.chars().enumerate() {
        let remaining = digits.len() - index;
        if index > 0 && remaining % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(character);
    }
    let signed = if negative {
        format!("-{grouped}")
    } else {
        grouped
    };
    if fraction.is_empty() {
        signed
    } else {
        format!("{signed}.{fraction}")
    }
}

fn format_date_serial(format: &str, serial: f64) -> Option<String> {
    use dsh_prelude::chrono::NaiveDate;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30)?;
    let days = serial.floor() as i64;
    let date = epoch.checked_add_days(if days >= 0 {
        dsh_prelude::chrono::Days::new(days as u64)
    } else {
        return None;
    })?;
    let mut out = format.to_owned();
    out = out.replace("yyyy", &format!("{:04}", date.year()));
    out = out.replace("yy", &format!("{:02}", date.year() % 100));
    out = out.replace("mm", &format!("{:02}", date.month()));
    out = out.replace("dd", &format!("{:02}", date.day()));
    Some(out)
}

trait MonthDay {
    fn year(&self) -> i32;
    fn month(&self) -> u32;
    fn day(&self) -> u32;
}

impl MonthDay for dsh_prelude::chrono::NaiveDate {
    fn year(&self) -> i32 {
        dsh_prelude::chrono::Datelike::year(self)
    }
    fn month(&self) -> u32 {
        dsh_prelude::chrono::Datelike::month(self)
    }
    fn day(&self) -> u32 {
        dsh_prelude::chrono::Datelike::day(self)
    }
}

/// File formats admitted by the spreadsheet preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExcelFormat {
    Xlsx,
    Xls,
    Csv,
    Tsv,
}

/// Resolve a registered filename to its parser.
pub fn excel_format(path: &str) -> Result<ExcelFormat, ExcelPreviewError> {
    let suffix = path
        .rsplit_once('.')
        .map(|(_, suffix)| suffix.to_lowercase())
        .unwrap_or_default();
    match suffix.as_str() {
        "xlsx" => Ok(ExcelFormat::Xlsx),
        "xls" => Ok(ExcelFormat::Xls),
        "csv" => Ok(ExcelFormat::Csv),
        "tsv" => Ok(ExcelFormat::Tsv),
        _ => Err(ExcelPreviewError::new(ExcelFailureCode::Invalid)),
    }
}

pub fn ordered_features(features: &[ExcelUnsupportedFeature]) -> Vec<ExcelUnsupportedFeature> {
    EXCEL_UNSUPPORTED_FEATURES
        .iter()
        .copied()
        .filter(|feature| features.contains(feature))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn format_cell_preserves_scalar_kind_and_display_text() {
        let cell = format_cell(
            Cell {
                v: Some(json!(1234.5)),
                ..Cell::default()
            },
            "#,##0.00",
        );
        assert_eq!(cell.m.as_deref(), Some("1,234.50"));
        assert_eq!(cell.ht, Some(2));
        assert_eq!(cell.ct.as_ref().map(|ct| ct.t.as_str()), Some("n"));
    }

    #[test]
    fn initial_selection_expands_an_a1_merge() {
        let mut config = SheetConfig::default();
        config.merge.insert(
            "0_0".into(),
            MergeRange {
                r: 0,
                c: 0,
                rs: 2,
                cs: 3,
            },
        );
        assert_eq!(initial_selection(&config)[0].row, [0, 1]);
        assert_eq!(initial_selection(&config)[0].column, [0, 2]);
    }
}
