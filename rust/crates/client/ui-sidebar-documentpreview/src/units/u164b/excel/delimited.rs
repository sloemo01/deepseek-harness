//! CSV and TSV parsing preserves every field as literal text.

use std::collections::BTreeMap;

use super::model::{
    Cell, CellData, ExcelFailureCode, ExcelFormat, ExcelLimits, ExcelPreview, ExcelPreviewError,
    Sheet, SheetConfig, format_cell, initial_selection,
};
use dsh_prelude::serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

fn decode_text(bytes: &[u8]) -> Result<String, ExcelPreviewError> {
    let encoding = if bytes.first() == Some(&0xff) && bytes.get(1) == Some(&0xfe) {
        TextEncoding::Utf16Le
    } else if bytes.first() == Some(&0xfe) && bytes.get(1) == Some(&0xff) {
        TextEncoding::Utf16Be
    } else {
        TextEncoding::Utf8
    };
    match encoding {
        TextEncoding::Utf8 => String::from_utf8(bytes.to_vec())
            .map(|text| text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
            .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Encoding)),
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            let body = &bytes[2.min(bytes.len())..];
            if body.len() % 2 != 0 {
                return Err(ExcelPreviewError::new(ExcelFailureCode::Encoding));
            }
            let be = encoding == TextEncoding::Utf16Be;
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| {
                    if be {
                        u16::from_be_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_le_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16(&units)
                .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Encoding))
        }
    }
}

/// Parse delimited UTF-8 or BOM-marked UTF-16 without type inference.
pub fn convert_delimited(
    bytes: &[u8],
    format: ExcelFormat,
    limits: ExcelLimits,
) -> Result<ExcelPreview, ExcelPreviewError> {
    if bytes.len() > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
    }
    if !matches!(format, ExcelFormat::Csv | ExcelFormat::Tsv) {
        return Err(ExcelPreviewError::new(ExcelFailureCode::Invalid));
    }
    let text = decode_text(bytes)?;
    let delimiter = if format == ExcelFormat::Csv {
        ','
    } else {
        '\t'
    };
    let rows = parse_delimited(&text, delimiter, limits)?;
    let row_count = rows.len();
    let column_count = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let mut celldata = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            let mut cell = Cell {
                v: Some(Value::String(value.clone())),
                ..Cell::default()
            };
            cell = format_cell(cell, "@");
            celldata.push(CellData { r, c, v: cell });
        }
    }
    let config = SheetConfig {
        merge: BTreeMap::new(),
        rowlen: BTreeMap::new(),
        columnlen: BTreeMap::new(),
        rowhidden: BTreeMap::new(),
        colhidden: BTreeMap::new(),
        border_info: Vec::new(),
    };
    Ok(ExcelPreview {
        sheets: vec![Sheet {
            id: "1".into(),
            name: match format {
                ExcelFormat::Csv => "CSV",
                ExcelFormat::Tsv => "TSV",
                _ => unreachable!(),
            }
            .into(),
            order: 0,
            status: 1,
            hide: 0,
            row: row_count.max(1),
            column: column_count,
            celldata,
            config: config.clone(),
            show_grid_lines: true,
            default_row_height: None,
            default_col_width: None,
            frozen: None,
            luckysheet_select_save: Some(initial_selection(&config)),
        }],
        missing_results: 0,
        unsupported_features: Vec::new(),
    })
}

fn parse_delimited(
    text: &str,
    delimiter: char,
    limits: ExcelLimits,
) -> Result<Vec<Vec<String>>, ExcelPreviewError> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    let mut max_column = 1usize;
    while let Some(character) = chars.next() {
        if in_quotes {
            if character == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(character);
            }
            continue;
        }
        if character == '"' && field.is_empty() && !quoted {
            quoted = true;
            in_quotes = true;
            continue;
        }
        if character == delimiter {
            row.push(std::mem::take(&mut field));
            quoted = false;
            continue;
        }
        if character == '\r' || character == '\n' {
            if character == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            max_column = max_column.max(row.len().max(1));
            let area = (rows.len() + 1).saturating_mul(max_column);
            if area > limits.max_cells {
                return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
            }
            rows.push(std::mem::take(&mut row));
            quoted = false;
            continue;
        }
        if quoted {
            return Err(ExcelPreviewError::new(ExcelFailureCode::Invalid));
        }
        field.push(character);
    }
    if in_quotes {
        return Err(ExcelPreviewError::new(ExcelFailureCode::Invalid));
    }
    if !field.is_empty() || !row.is_empty() || quoted {
        row.push(field);
        max_column = max_column.max(row.len().max(1));
        if rows.len().saturating_add(1).saturating_mul(max_column) > limits.max_cells {
            return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
        }
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_preserves_literals_quotes_newlines_and_empty_rows() {
        let rows =
            parse_delimited("a,\"b\n\"\"x\"\"\"\n\n1,", ',', ExcelLimits::default()).unwrap();
        assert_eq!(rows[0], vec!["a", "b\n\"x\""]);
        assert_eq!(rows[1], vec![""]);
        assert_eq!(rows[2], vec!["1", ""]);
    }

    #[test]
    fn rejects_broken_quotes() {
        assert!(parse_delimited("a,\"unclosed", ',', ExcelLimits::default()).is_err());
    }

    #[test]
    fn utf8_bom_is_not_part_of_the_first_cell() {
        let preview = convert_delimited(
            "\u{feff}a,b".as_bytes(),
            ExcelFormat::Csv,
            ExcelLimits::default(),
        )
        .unwrap();
        assert_eq!(
            preview.sheets[0].celldata[0]
                .v
                .v
                .as_ref()
                .and_then(Value::as_str),
            Some("a")
        );
    }
}
