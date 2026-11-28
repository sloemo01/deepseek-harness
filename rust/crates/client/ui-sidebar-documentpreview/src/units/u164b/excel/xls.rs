//! Legacy BIFF workbooks mapped to saved values and basic spreadsheet layout.
//!
//! The reader implements the unencrypted compound-file/BIFF subset produced by
//! Excel and SheetJS: workbook stream extraction, shared strings, scalar cells,
//! saved formula results and simple RPN formulas, dimensions, merges, row/column
//! layout, hidden sheets, number formats and the 1904 date epoch.

use std::collections::{BTreeMap, HashMap};

use dsh_prelude::serde_json::{Number, Value};

use super::model::{
    Cell, CellData, ExcelFailureCode, ExcelLimits, ExcelPreview, ExcelPreviewError, MergeRange,
    Sheet, SheetConfig, format_cell, initial_selection,
};
use super::xlsx::column_pixels;

const END_OF_CHAIN: u32 = 0xffff_fffe;
const FREE_SECTOR: u32 = 0xffff_ffff;
const FAT_SECTOR: u32 = 0xffff_fffd;
const DIFAT_SECTOR: u32 = 0xffff_fffc;

fn json_number(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn invalid<T>() -> Result<T, ExcelPreviewError> {
    Err(ExcelPreviewError::new(ExcelFailureCode::Invalid))
}

/// Decode a binary XLS workbook without accepting renamed text or HTML files.
pub fn convert_xls(bytes: &[u8], limits: ExcelLimits) -> Result<ExcelPreview, ExcelPreviewError> {
    if bytes.len() > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
    }
    let compound = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]
        .iter()
        .enumerate()
        .all(|(index, value)| bytes.get(index) == Some(value));
    let biff_version = bytes.get(1).copied();
    let raw_biff = bytes.first() == Some(&0x09)
        && biff_version.is_some_and(|version| [0x00, 0x02, 0x04, 0x08].contains(&version));
    if !compound && !raw_biff {
        return invalid();
    }
    let workbook = if compound {
        read_compound_workbook(bytes)
            .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?
    } else {
        bytes.to_vec()
    };
    let parsed = parse_biff_workbook(&workbook)
        .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    map_xls_workbook(parsed, limits)
}

fn u16le(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
    ]))
}
fn u32le(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
        *bytes.get(offset + 2)?,
        *bytes.get(offset + 3)?,
    ]))
}
fn u64le(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
        *bytes.get(offset + 2)?,
        *bytes.get(offset + 3)?,
        *bytes.get(offset + 4)?,
        *bytes.get(offset + 5)?,
        *bytes.get(offset + 6)?,
        *bytes.get(offset + 7)?,
    ]))
}
fn f64le(bytes: &[u8], offset: usize) -> Option<f64> {
    Some(f64::from_bits(u64le(bytes, offset)?))
}

fn sector(bytes: &[u8], index: u32, size: usize) -> Option<&[u8]> {
    if index >= 0xffff_fff0 {
        return None;
    }
    let start = (index as usize + 1).checked_mul(size)?;
    let end = start.checked_add(size)?;
    bytes.get(start..end)
}

fn chain(fat: &[u32], start: u32, limit: usize) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    let mut current = start;
    while current != END_OF_CHAIN && current != FREE_SECTOR {
        if current >= 0xffff_fff0 || out.len() >= limit || out.contains(&current) {
            return None;
        }
        out.push(current);
        current = *fat.get(current as usize)?;
    }
    Some(out)
}

fn read_compound_workbook(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 512 {
        return None;
    }
    let sector_size = 1usize
        .checked_shl(u32::from(u16le(bytes, 30)?))
        .filter(|size| *size >= 512 && *size <= 4096)?;
    let mini_size = 1usize
        .checked_shl(u32::from(u16le(bytes, 32)?))
        .filter(|size| *size == 64)?;
    let fat_count = u32le(bytes, 44)? as usize;
    let first_directory = u32le(bytes, 48)?;
    let mini_cutoff = u32le(bytes, 56)? as usize;
    let first_mini_fat = u32le(bytes, 60)?;
    let mini_fat_count = u32le(bytes, 64)? as usize;
    let first_difat = u32le(bytes, 68)?;
    let difat_count = u32le(bytes, 72)? as usize;
    let mut difat = Vec::new();
    for index in 0..109 {
        let value = u32le(bytes, 76 + index * 4)?;
        if value != FREE_SECTOR {
            difat.push(value);
        }
    }
    let mut difat_sector = first_difat;
    for _ in 0..difat_count {
        let data = sector(bytes, difat_sector, sector_size)?;
        for index in 0..(sector_size / 4 - 1) {
            let value = u32le(data, index * 4)?;
            if value != FREE_SECTOR {
                difat.push(value);
            }
        }
        difat_sector = u32le(data, sector_size - 4)?;
        if difat_sector == END_OF_CHAIN {
            break;
        }
    }
    if difat.len() < fat_count {
        return None;
    }
    let mut fat = Vec::new();
    for sector_index in difat.iter().take(fat_count) {
        let data = sector(bytes, *sector_index, sector_size)?;
        for index in 0..sector_size / 4 {
            fat.push(u32le(data, index * 4)?);
        }
    }
    let read_chain_bytes = |start: u32| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for index in chain(&fat, start, fat.len())? {
            out.extend_from_slice(sector(bytes, index, sector_size)?);
        }
        Some(out)
    };
    let directory = read_chain_bytes(first_directory)?;
    #[derive(Clone)]
    struct DirEntry {
        name: String,
        kind: u8,
        start: u32,
        size: usize,
    }
    let mut entries = Vec::new();
    for offset in (0..directory.len()).step_by(128) {
        let name_len = u16le(&directory, offset + 64).unwrap_or(0) as usize;
        if name_len < 2 || offset + 64 + name_len > directory.len() {
            continue;
        }
        let units: Vec<u16> = directory[offset..offset + name_len - 2]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let name = String::from_utf16_lossy(&units);
        entries.push(DirEntry {
            name,
            kind: *directory.get(offset + 66)?,
            start: u32le(&directory, offset + 116)?,
            size: u64le(&directory, offset + 120)? as usize,
        });
    }
    let root = entries.iter().find(|entry| entry.kind == 5)?;
    let workbook_entry = entries.iter().find(|entry| {
        entry.kind == 2
            && (entry.name.eq_ignore_ascii_case("workbook")
                || entry.name.eq_ignore_ascii_case("book"))
    })?;
    let read_mini_chain = |start: u32| -> Option<Vec<u8>> {
        let mini_fat_bytes = if mini_fat_count == 0 {
            Vec::new()
        } else {
            read_chain_bytes(first_mini_fat)?
        };
        let mut mini_fat = Vec::new();
        for index in 0..mini_fat_bytes.len() / 4 {
            mini_fat.push(u32le(&mini_fat_bytes, index * 4)?);
        }
        let mini_stream = read_chain_bytes(root.start)?;
        let mut out = Vec::new();
        let mut current = start;
        while current != END_OF_CHAIN && current != FREE_SECTOR {
            if current as usize >= mini_fat.len() || out.len() > workbook_entry.size + mini_size {
                return None;
            }
            let start_byte = current as usize * mini_size;
            out.extend_from_slice(mini_stream.get(start_byte..start_byte + mini_size)?);
            current = mini_fat[current as usize];
        }
        Some(out)
    };
    let stream = if workbook_entry.size < mini_cutoff {
        read_mini_chain(workbook_entry.start)?
    } else {
        read_chain_bytes(workbook_entry.start)?
    };
    Some(stream[..workbook_entry.size.min(stream.len())].to_vec())
}

#[derive(Clone, Debug, Default)]
pub struct XlsWorkbook {
    pub sheets: Vec<XlsSheet>,
    pub date1904: bool,
}

#[derive(Clone, Debug, Default)]
pub struct XlsSheet {
    pub name: String,
    pub hidden: bool,
    pub cells: BTreeMap<(usize, usize), XlsCell>,
    pub merges: Vec<((usize, usize), (usize, usize))>,
    pub rows: BTreeMap<usize, RowInfo>,
    pub cols: BTreeMap<usize, ColInfo>,
    pub max_row: usize,
    pub max_column: usize,
}

#[derive(Clone, Debug, Default)]
pub struct RowInfo {
    pub height_points: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ColInfo {
    pub width_characters: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub enum XlsValue {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    Error(String),
}

impl Default for XlsValue {
    fn default() -> Self {
        Self::Empty
    }
}

#[derive(Clone, Debug, Default)]
pub struct XlsCell {
    pub value: XlsValue,
    pub formula: Option<String>,
    pub format: String,
}

fn parse_biff_workbook(bytes: &[u8]) -> Option<XlsWorkbook> {
    let mut records = Vec::new();
    let mut cursor = 0usize;
    while cursor + 4 <= bytes.len() {
        let id = u16le(bytes, cursor)?;
        let len = u16le(bytes, cursor + 2)? as usize;
        let start = cursor + 4;
        let end = start.checked_add(len)?;
        if end > bytes.len() {
            return None;
        }
        records.push((id, &bytes[start..end], cursor));
        cursor = end;
    }
    let mut declarations = Vec::new();
    let mut date1904 = false;
    let mut formats: HashMap<usize, String> = HashMap::new();
    let mut xfs = Vec::new();
    let mut sst_data = Vec::new();
    let mut in_sst = false;
    let mut sheet_records: Vec<Vec<(u16, &[u8])>> = Vec::new();
    let mut current_sheet: Option<Vec<(u16, &[u8])>> = None;
    for (id, data, _offset) in records {
        match id {
            0x0085 => {
                if data.len() >= 8 {
                    let hidden = data[4] & 0x03 != 0;
                    let len = data[6] as usize;
                    let flags = data[7];
                    let name = if flags & 1 != 0 {
                        let units: Vec<u16> = data[8..]
                            .chunks_exact(2)
                            .take(len)
                            .filter_map(|pair| {
                                pair.try_into()
                                    .ok()
                                    .map(|bytes: [u8; 2]| u16::from_le_bytes(bytes))
                            })
                            .collect();
                        String::from_utf16_lossy(&units)
                    } else {
                        String::from_utf8_lossy(&data[8..(8 + len).min(data.len())]).into_owned()
                    };
                    declarations.push((name, hidden));
                }
            }
            0x0022 if data.len() >= 2 => date1904 = u16le(data, 0) == Some(1),
            0x041e if data.len() >= 3 => {
                let index = u16le(data, 0)? as usize;
                if let Some((text, _)) = read_biff_string(data, 2) {
                    formats.insert(index, text);
                }
            }
            0x00e0 if data.len() >= 4 => xfs.push(u16le(data, 2)? as usize),
            0x00fc => {
                in_sst = true;
                sst_data.extend_from_slice(data);
            }
            0x003c if in_sst && current_sheet.is_none() => sst_data.extend_from_slice(data),
            0x0809 => {
                let kind = u16le(data, 2).unwrap_or(0);
                if kind == 0x0010 {
                    current_sheet = Some(Vec::new());
                }
                in_sst = false;
            }
            0x000a => {
                if let Some(records) = current_sheet.take() {
                    sheet_records.push(records);
                }
            }
            _ => {
                if id != 0x003c {
                    in_sst = false;
                }
            }
        }
        if let Some(records) = current_sheet.as_mut() {
            records.push((id, data));
        }
    }
    if let Some(records) = current_sheet.take() {
        sheet_records.push(records);
    }
    let shared = parse_sst(&sst_data).unwrap_or_default();
    if declarations.len() < sheet_records.len() {
        while declarations.len() < sheet_records.len() {
            declarations.push((format!("Sheet{}", declarations.len() + 1), false));
        }
    }
    let mut sheets = Vec::new();
    for (index, records) in sheet_records.into_iter().enumerate() {
        let (name, hidden) = declarations
            .get(index)
            .cloned()
            .unwrap_or((format!("Sheet{}", index + 1), false));
        sheets.push(parse_biff_sheet(
            records, &shared, &formats, &xfs, name, hidden,
        )?);
    }
    Some(XlsWorkbook { sheets, date1904 })
}

fn read_biff_string(data: &[u8], offset: usize) -> Option<(String, usize)> {
    let len = u16le(data, offset)? as usize;
    let flags = *data.get(offset + 2)?;
    let mut cursor = offset + 3;
    let rich_runs = if flags & 0x08 != 0 {
        let value = u16le(data, cursor)? as usize;
        cursor += 2;
        value
    } else {
        0
    };
    let extension = if flags & 0x04 != 0 {
        let value = u32le(data, cursor)? as usize;
        cursor += 4;
        value
    } else {
        0
    };
    let text = if flags & 1 != 0 {
        let byte_len = len.checked_mul(2)?;
        let units: Vec<u16> = data
            .get(cursor..cursor + byte_len)?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        cursor += byte_len;
        String::from_utf16_lossy(&units)
    } else {
        let bytes = data.get(cursor..cursor + len)?;
        cursor += len;
        String::from_utf8_lossy(bytes).into_owned()
    };
    cursor = cursor.checked_add(rich_runs.checked_mul(4)?.checked_add(extension)?)?;
    Some((text, cursor))
}

fn parse_sst(data: &[u8]) -> Option<Vec<String>> {
    if data.len() < 8 {
        return Some(Vec::new());
    }
    let unique = u32le(data, 4)? as usize;
    let mut strings = Vec::new();
    let mut cursor = 8usize;
    for _ in 0..unique {
        let (text, next) = read_biff_string(data, cursor)?;
        strings.push(text);
        cursor = next;
    }
    Some(strings)
}

fn parse_biff_sheet(
    records: Vec<(u16, &[u8])>,
    shared: &[String],
    formats: &HashMap<usize, String>,
    xfs: &[usize],
    name: String,
    hidden: bool,
) -> Option<XlsSheet> {
    let mut sheet = XlsSheet {
        name,
        hidden,
        max_row: 1,
        max_column: 1,
        ..XlsSheet::default()
    };
    let format_for = |xf_index: usize| -> String {
        let format_index = xfs.get(xf_index).copied().unwrap_or(0);
        builtin_xls_format(format_index)
            .map(str::to_owned)
            .or_else(|| formats.get(&format_index).cloned())
            .unwrap_or_else(|| "General".into())
    };
    for (id, data) in records {
        match id {
            0x0200 if data.len() >= 10 => {
                sheet.max_row = sheet.max_row.max(u32le(data, 4)? as usize);
                sheet.max_column = sheet.max_column.max(u16le(data, 8)? as usize);
            }
            0x007d if data.len() >= 12 => {
                let first = u16le(data, 0)? as usize;
                let last = u16le(data, 2)? as usize;
                let width = u16le(data, 4)? as f64 / 256.0;
                let hidden = u16le(data, 8)? & 1 != 0;
                for column in first..=last.min(first + 255) {
                    sheet.cols.insert(
                        column,
                        ColInfo {
                            width_characters: Some(width),
                            hidden,
                        },
                    );
                    sheet.max_column = sheet.max_column.max(column + 1);
                }
            }
            0x0208 if data.len() >= 16 => {
                let row = u16le(data, 0)? as usize;
                let twips = u16le(data, 6)? as f64;
                let flags = u16le(data, 12)?;
                sheet.rows.insert(
                    row,
                    RowInfo {
                        height_points: Some(twips / 20.0),
                        hidden: flags & 0x20 != 0,
                    },
                );
                sheet.max_row = sheet.max_row.max(row + 1);
            }
            0x00fd if data.len() >= 10 => {
                insert_cell(
                    &mut sheet,
                    u16le(data, 0)? as usize,
                    u16le(data, 2)? as usize,
                    XlsCell {
                        value: shared
                            .get(u32le(data, 6)? as usize)
                            .cloned()
                            .map(XlsValue::Text)
                            .unwrap_or(XlsValue::Empty),
                        formula: None,
                        format: format_for(u16le(data, 4)? as usize),
                    },
                );
            }
            0x0203 if data.len() >= 14 => {
                insert_cell(
                    &mut sheet,
                    u16le(data, 0)? as usize,
                    u16le(data, 2)? as usize,
                    XlsCell {
                        value: XlsValue::Number(f64le(data, 6)?),
                        formula: None,
                        format: format_for(u16le(data, 4)? as usize),
                    },
                );
            }
            0x027e if data.len() >= 10 => {
                insert_cell(
                    &mut sheet,
                    u16le(data, 0)? as usize,
                    u16le(data, 2)? as usize,
                    XlsCell {
                        value: XlsValue::Number(decode_rk(u32le(data, 6)?)),
                        formula: None,
                        format: format_for(u16le(data, 4)? as usize),
                    },
                );
            }
            0x00bd if data.len() >= 6 => {
                let row = u16le(data, 0)? as usize;
                let first = u16le(data, 2)? as usize;
                let last = u16le(data, data.len() - 2)? as usize;
                let count = last.saturating_sub(first).saturating_add(1);
                for index in 0..count {
                    let offset = 4 + index * 6;
                    if offset + 6 > data.len() - 2 {
                        break;
                    }
                    insert_cell(
                        &mut sheet,
                        row,
                        first + index,
                        XlsCell {
                            value: XlsValue::Number(decode_rk(u32le(data, offset + 2)?)),
                            formula: None,
                            format: format_for(u16le(data, offset)? as usize),
                        },
                    );
                }
            }
            0x0205 if data.len() >= 8 => {
                let value = data[6];
                let error = data[7] != 0;
                insert_cell(
                    &mut sheet,
                    u16le(data, 0)? as usize,
                    u16le(data, 2)? as usize,
                    XlsCell {
                        value: if error {
                            XlsValue::Error(
                                match value {
                                    0x00 => "#NULL!",
                                    0x07 => "#DIV/0!",
                                    0x0f => "#VALUE!",
                                    0x17 => "#REF!",
                                    0x1d => "#NAME?",
                                    0x24 => "#NUM!",
                                    _ => "#N/A",
                                }
                                .into(),
                            )
                        } else {
                            XlsValue::Bool(value != 0)
                        },
                        formula: None,
                        format: format_for(u16le(data, 4)? as usize),
                    },
                );
            }
            0x0204 if data.len() >= 8 => {
                let len = u16le(data, 6)? as usize;
                let text =
                    String::from_utf8_lossy(data.get(8..8 + len).unwrap_or(&[])).into_owned();
                insert_cell(
                    &mut sheet,
                    u16le(data, 0)? as usize,
                    u16le(data, 2)? as usize,
                    XlsCell {
                        value: XlsValue::Text(text),
                        formula: None,
                        format: format_for(u16le(data, 4)? as usize),
                    },
                );
            }
            0x0006 if data.len() >= 22 => {
                let value = parse_formula_result(&data[6..14]);
                let token_len = u16le(data, 20)? as usize;
                let tokens = data.get(22..22 + token_len).unwrap_or(&[]);
                insert_cell(
                    &mut sheet,
                    u16le(data, 0)? as usize,
                    u16le(data, 2)? as usize,
                    XlsCell {
                        value,
                        formula: parse_formula_tokens(tokens),
                        format: format_for(u16le(data, 4)? as usize),
                    },
                );
            }
            0x00e5 if data.len() >= 2 => {
                let count = u16le(data, 0)? as usize;
                for index in 0..count {
                    let offset = 2 + index * 8;
                    if offset + 8 > data.len() {
                        break;
                    }
                    let start = (
                        u16le(data, offset)? as usize,
                        u16le(data, offset + 4)? as usize,
                    );
                    let end = (
                        u16le(data, offset + 2)? as usize,
                        u16le(data, offset + 6)? as usize,
                    );
                    sheet.max_row = sheet.max_row.max(end.0 + 1);
                    sheet.max_column = sheet.max_column.max(end.1 + 1);
                    sheet.merges.push((start, end));
                }
            }
            _ => {}
        }
    }
    Some(sheet)
}

fn insert_cell(sheet: &mut XlsSheet, row: usize, column: usize, cell: XlsCell) {
    sheet.max_row = sheet.max_row.max(row + 1);
    sheet.max_column = sheet.max_column.max(column + 1);
    sheet.cells.insert((row, column), cell);
}

fn decode_rk(value: u32) -> f64 {
    let divide = value & 1 != 0;
    let integer = value & 2 != 0;
    let mut out = if integer {
        (value as i32 >> 2) as f64
    } else {
        f64::from_bits((u64::from(value & 0xffff_fffc)) << 32)
    };
    if divide {
        out /= 100.0;
    }
    out
}

fn parse_formula_result(bytes: &[u8]) -> XlsValue {
    if bytes.len() < 8 {
        return XlsValue::Empty;
    }
    if bytes[6] == 0xff && bytes[7] == 0xff {
        return match bytes[0] {
            0 => XlsValue::Empty,
            1 => XlsValue::Bool(bytes[2] != 0),
            2 => XlsValue::Error("#VALUE!".into()),
            _ => XlsValue::Empty,
        };
    }
    XlsValue::Number(f64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8])))
}

fn parse_formula_tokens(tokens: &[u8]) -> Option<String> {
    let mut stack: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    while cursor < tokens.len() {
        let token = tokens[cursor];
        cursor += 1;
        match token {
            0x1e if cursor + 2 <= tokens.len() => {
                stack.push(u16le(tokens, cursor)?.to_string());
                cursor += 2;
            }
            0x1f if cursor + 8 <= tokens.len() => {
                stack.push(crate::units::u164b::excel::model::format_number(
                    "General",
                    f64le(tokens, cursor)?,
                ));
                cursor += 8;
            }
            0x03 | 0x04 | 0x05 | 0x06 | 0x08 => {
                let right = stack.pop()?;
                let left = stack.pop()?;
                let op = match token {
                    0x03 => "+",
                    0x04 => "-",
                    0x05 => "*",
                    0x06 => "/",
                    _ => "&",
                };
                stack.push(format!("{left}{op}{right}"));
            }
            0x10 | 0x11 | 0x12 => {
                let top = stack.pop()?;
                let op = match token {
                    0x10 => "<",
                    0x11 => "<=",
                    _ => "=",
                };
                let left = stack.pop()?;
                stack.push(format!("{left}{op}{top}"));
            }
            _ => return Some(stack.last().cloned().unwrap_or_default()),
        }
    }
    stack.pop().filter(|formula| !formula.is_empty())
}

fn builtin_xls_format(index: usize) -> Option<&'static str> {
    Some(match index {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        14 => "yyyy-mm-dd",
        49 => "@",
        _ => return None,
    })
}

fn is_date_format(format: &str) -> bool {
    let lower = format.to_lowercase();
    lower.contains('y') && lower.contains('d')
}

/// Map parsed legacy workbook values and optional BIFF layout metadata.
pub fn map_xls_workbook(
    workbook: XlsWorkbook,
    limits: ExcelLimits,
) -> Result<ExcelPreview, ExcelPreviewError> {
    if workbook.sheets.is_empty() || !workbook.sheets.iter().any(|sheet| !sheet.hidden) {
        return Err(ExcelPreviewError::new(ExcelFailureCode::Invalid));
    }
    let mut area = 0usize;
    let mut missing_results = 0usize;
    let active_order = workbook
        .sheets
        .iter()
        .position(|sheet| !sheet.hidden)
        .unwrap_or(0);
    let mut sheets = Vec::new();
    for (order, source) in workbook.sheets.iter().enumerate() {
        let row = source.max_row.max(1);
        let column = source.max_column.max(1);
        let sheet_area = row
            .checked_mul(column)
            .and_then(|value| area.checked_add(value))
            .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::TooLarge))?;
        if sheet_area > limits.max_cells {
            return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
        }
        area = sheet_area;
        let mut config = SheetConfig::default();
        for (index, info) in &source.rows {
            if let Some(height) = info.height_points {
                config.rowlen.insert(*index, height * 96.0 / 72.0);
            }
            if info.hidden {
                config.rowhidden.insert(*index, 0);
            }
        }
        for (index, info) in &source.cols {
            if let Some(width) = info.width_characters {
                config.columnlen.insert(*index, column_pixels(width));
            }
            if info.hidden {
                config.colhidden.insert(*index, 0);
            }
        }
        let mut cells: BTreeMap<(usize, usize), CellData> = BTreeMap::new();
        for ((r, c), source_cell) in &source.cells {
            let mut cell = Cell::default();
            if let Some(formula) = &source_cell.formula {
                cell.f = Some(format!("={formula}"));
            }
            let mut serial_date_adjustment = 0.0;
            match &source_cell.value {
                XlsValue::Empty => {}
                XlsValue::Text(value) => cell.v = Some(Value::String(value.clone())),
                XlsValue::Number(value) => {
                    let mut value = *value;
                    if workbook.date1904 && is_date_format(&source_cell.format) {
                        value += 1462.0;
                        serial_date_adjustment = 1462.0;
                    }
                    let _ = serial_date_adjustment;
                    cell.v = Some(json_number(value));
                }
                XlsValue::Bool(value) => cell.v = Some(Value::Bool(*value)),
                XlsValue::Error(value) => cell.v = Some(Value::String(value.clone())),
            }
            if cell.f.is_some() && cell.v.is_none() {
                missing_results += 1;
            }
            let cell = format_cell(cell, &source_cell.format);
            cells.insert(
                (*r, *c),
                CellData {
                    r: *r,
                    c: *c,
                    v: cell,
                },
            );
        }
        for (start, end) in &source.merges {
            let merge = MergeRange {
                r: start.0,
                c: start.1,
                rs: end.0 - start.0 + 1,
                cs: end.1 - start.1 + 1,
            };
            config
                .merge
                .insert(format!("{}_{}", start.0, start.1), merge.clone());
            for r in start.0..=end.0 {
                for c in start.1..=end.1 {
                    let key = (r, c);
                    if r == start.0 && c == start.1 {
                        let mut cell = cells.remove(&key).unwrap_or(CellData {
                            r,
                            c,
                            v: Cell::default(),
                        });
                        cell.v.mc = Some(super::model::MergeReference {
                            r: merge.r,
                            c: merge.c,
                            rs: Some(merge.rs),
                            cs: Some(merge.cs),
                        });
                        cells.insert(key, cell);
                    } else {
                        cells.insert(
                            key,
                            CellData {
                                r,
                                c,
                                v: Cell {
                                    mc: Some(super::model::MergeReference {
                                        r: start.0,
                                        c: start.1,
                                        rs: None,
                                        cs: None,
                                    }),
                                    ..Cell::default()
                                },
                            },
                        );
                    }
                }
            }
        }
        let visible = !source.hidden;
        sheets.push(Sheet {
            id: (order + 1).to_string(),
            name: source.name.clone(),
            order,
            status: usize::from(order == active_order) as u8,
            hide: u8::from(!visible),
            row,
            column,
            config: config.clone(),
            celldata: cells.into_values().collect(),
            show_grid_lines: true,
            default_row_height: None,
            default_col_width: None,
            frozen: None,
            luckysheet_select_save: Some(initial_selection(&config)),
        });
    }
    Ok(ExcelPreview {
        sheets,
        missing_results,
        unsupported_features: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rk_decodes_integers_and_hundredths() {
        assert_eq!(decode_rk((42 << 2) | 2), 42.0);
        assert_eq!(decode_rk((1234 << 2) | 3), 12.34);
    }

    #[test]
    fn parses_simple_additive_formula_tokens() {
        assert_eq!(
            parse_formula_tokens(&[0x1e, 1, 0, 0x1e, 2, 0, 0x03]).as_deref(),
            Some("1+2")
        );
    }

    #[test]
    fn rejects_renamed_text() {
        assert!(convert_xls(b"a,b\n1,2", ExcelLimits::default()).is_err());
    }
}
