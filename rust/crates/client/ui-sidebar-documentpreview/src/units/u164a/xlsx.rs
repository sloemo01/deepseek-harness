//! Native XLSX conversion over the OOXML package reader.
//!
//! This is intentionally dependency-free because this migration unit cannot
//! change the workspace lockfile. It implements the workbook pieces consumed
//! by the preview: sheets, relationships, shared strings, styles, theme colors,
//! values/formula caches, merges, dimensions, hidden rows/columns, gridline and
//! frozen-pane state, and drawing/conditional-formatting detection. XLS binary
//! BIFF is a distinct container and remains an integration-blocked parser.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::{Map, Value, json};

use super::archive::{ArchiveError, ZipArchive, decode_xml, resolve_part};
use super::excel::{
    EXCEL_UNSUPPORTED_FEATURES, ExcelCellData, ExcelErrorCode, ExcelLimits, ExcelPreview,
    ExcelPreviewError, ExcelSheet, format_cell, initial_selection,
};

#[derive(Debug, Clone)]
struct Element {
    name: String,
    attrs: HashMap<String, String>,
    inner: String,
}

fn decode_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        output.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(end) = rest.find(';') else {
            output.push_str(rest);
            return output;
        };
        let entity = &rest[1..end];
        match entity {
            "amp" => output.push('&'),
            "lt" => output.push('<'),
            "gt" => output.push('>'),
            "quot" => output.push('"'),
            "apos" => output.push('\''),
            value if value.starts_with("#x") || value.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&value[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    output.push(ch);
                }
            }
            value if value.starts_with('#') => {
                if let Some(ch) = value[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    output.push(ch);
                }
            }
            _ => {
                output.push('&');
                output.push_str(entity);
                output.push(';');
            }
        }
        rest = &rest[end + 1..];
    }
    output.push_str(rest);
    output
}

fn parse_attrs(source: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        while pos < bytes.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b'/') {
            pos += 1;
        }
        let start = pos;
        while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'=' {
            pos += 1;
        }
        if start == pos {
            pos += 1;
            continue;
        }
        let name = source[start..pos].trim_end_matches('/').to_owned();
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] != b'=' {
            attrs.insert(name, String::new());
            continue;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() || !matches!(bytes[pos], b'\'' | b'"') {
            continue;
        }
        let quote = bytes[pos];
        pos += 1;
        let value_start = pos;
        while pos < bytes.len() && bytes[pos] != quote {
            pos += 1;
        }
        attrs.insert(name, decode_entities(&source[value_start..pos]));
        pos += 1;
    }
    attrs
}

fn tag_end(xml: &str, start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut quote = None;
    let mut pos = start;
    while pos < bytes.len() {
        match (quote, bytes[pos]) {
            (None, b'\'' | b'"') => quote = Some(bytes[pos]),
            (Some(q), b) if b == q => quote = None,
            (None, b'>') => return Some(pos),
            _ => {}
        }
        pos += 1;
    }
    None
}

/// Scan non-nested element occurrences by local XML name. Spreadsheet XML
/// schema elements used here never recursively nest an element in itself.
fn elements(xml: &str, wanted: &str) -> Vec<Element> {
    let mut found = Vec::new();
    let bytes = xml.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(relative) = xml[pos..].find('<') else {
            break;
        };
        let open = pos + relative;
        if open + 1 >= bytes.len() || matches!(bytes[open + 1], b'/' | b'?' | b'!') {
            pos = open + 1;
            continue;
        }
        let mut name_end = open + 1;
        while name_end < bytes.len()
            && !bytes[name_end].is_ascii_whitespace()
            && !matches!(bytes[name_end], b'/' | b'>')
        {
            name_end += 1;
        }
        let full_name = &xml[open + 1..name_end];
        let Some(end) = tag_end(xml, name_end) else {
            break;
        };
        let self_closing = xml[..end].trim_end().ends_with('/');
        let local = full_name.rsplit(':').next().unwrap_or(full_name);
        if local == wanted {
            let attr_source = &xml[name_end..end];
            let inner = if self_closing {
                String::new()
            } else {
                let closing = format!("</{full_name}>");
                xml[end + 1..]
                    .find(&closing)
                    .map(|close| xml[end + 1..end + 1 + close].to_owned())
                    .unwrap_or_default()
            };
            found.push(Element {
                name: full_name.to_owned(),
                attrs: parse_attrs(attr_source),
                inner,
            });
        }
        pos = end + 1;
    }
    found
}

fn first_element(xml: &str, wanted: &str) -> Option<Element> {
    elements(xml, wanted).into_iter().next()
}

fn text_content(xml: &str) -> String {
    let mut output = String::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        output.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        rest = &rest[open + close + 1..];
    }
    output.push_str(rest);
    decode_entities(&output)
}

fn element_text(xml: &str, wanted: &str) -> Option<String> {
    first_element(xml, wanted).map(|element| text_content(&element.inner))
}

fn all_text(xml: &str, wanted: &str) -> String {
    elements(xml, wanted)
        .iter()
        .map(|element| text_content(&element.inner))
        .collect()
}

fn attr<'a>(element: &'a Element, name: &str) -> Option<&'a str> {
    element
        .attrs
        .get(name)
        .or_else(|| element.attrs.get(&format!("r:{name}")))
        .map(String::as_str)
}

fn parse_u32(value: Option<&str>) -> Option<u32> {
    value?.parse().ok()
}

fn column_index(letters: &str) -> Option<u32> {
    let mut value = 0u32;
    for byte in letters.bytes() {
        if !byte.is_ascii_alphabetic() {
            return None;
        }
        value = value
            .checked_mul(26)?
            .checked_add((byte.to_ascii_uppercase() - b'A' + 1) as u32)?;
    }
    value.checked_sub(1)
}

fn cell_position(reference: &str) -> Option<(u32, u32)> {
    let split = reference.find(|c: char| c.is_ascii_digit())?;
    let column = column_index(&reference[..split])?;
    let row = reference[split..].parse::<u32>().ok()?.checked_sub(1)?;
    Some((row, column))
}

fn a1_reference(row: u32, column: u32) -> String {
    let mut n = column + 1;
    let mut letters = Vec::new();
    while n > 0 {
        n -= 1;
        letters.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    letters.reverse();
    format!("{}{}", letters.into_iter().collect::<String>(), row + 1)
}

fn invalid() -> ExcelPreviewError {
    ExcelPreviewError::new(ExcelErrorCode::Invalid)
}

fn too_large() -> ExcelPreviewError {
    ExcelPreviewError::new(ExcelErrorCode::TooLarge)
}

fn archive_invalid(_: ArchiveError) -> ExcelPreviewError {
    invalid()
}

fn bool_attr(element: &Element, name: &str) -> bool {
    matches!(attr(element, name), Some("1" | "true" | "TRUE"))
}

fn rgb_color(attrs: &HashMap<String, String>, themes: &[Option<String>]) -> Option<String> {
    let rgb = attrs
        .get("rgb")
        .map(|rgb| rgb.trim_start_matches('#'))
        .map(|rgb| &rgb[rgb.len().saturating_sub(6)..])
        .map(str::to_owned)
        .or_else(|| {
            attrs
                .get("theme")
                .and_then(|index| index.parse::<usize>().ok())
                .and_then(|index| themes.get(index))
                .and_then(|x| x.clone())
        })?;
    if rgb.len() != 6 || !rgb.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let tint = attrs
        .get("tint")
        .and_then(|x| x.parse::<f64>().ok())
        .unwrap_or(0.0);
    if tint == 0.0 {
        return Some(format!("#{rgb}"));
    }
    let mut out = String::from("#");
    for index in 0..3 {
        let channel = u8::from_str_radix(&rgb[index * 2..index * 2 + 2], 16).ok()? as f64;
        let shifted = if tint < 0.0 {
            channel * (1.0 + tint)
        } else {
            channel * (1.0 - tint) + 255.0 * tint
        };
        out.push_str(&format!("{:02x}", shifted.round().clamp(0.0, 255.0) as u8));
    }
    Some(out)
}

fn theme_colors(archive: &ZipArchive) -> Vec<Option<String>> {
    let Some(bytes) = archive.part("xl/theme/theme1.xml") else {
        return Vec::new();
    };
    let Ok(xml) = decode_xml(bytes) else {
        return Vec::new();
    };
    const ORDER: [&str; 12] = [
        "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5",
        "accent6", "hlink", "folHlink",
    ];
    ORDER
        .iter()
        .map(|name| {
            let element = first_element(&xml, name)?;
            if let Some(rgb) = first_element(&element.inner, "srgbClr")
                .and_then(|x| attr(&x, "val").map(str::to_owned))
            {
                Some(rgb)
            } else {
                first_element(&element.inner, "sysClr")
                    .and_then(|x| attr(&x, "lastClr").map(str::to_owned))
            }
        })
        .collect()
}

#[derive(Default)]
struct Styles {
    formats: Vec<String>,
    fonts: Vec<Map<String, Value>>,
    fills: Vec<Option<String>>,
    borders: Vec<[Option<(u8, String)>; 4]>,
}

fn builtin_number_format(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

fn parse_styles(xml: &str, themes: &[Option<String>]) -> Styles {
    let mut custom_formats = HashMap::new();
    for numfmt in elements(xml, "numFmt") {
        if let (Some(id), Some(code)) = (
            parse_u32(attr(&numfmt, "numFmtId")),
            attr(&numfmt, "formatCode"),
        ) {
            custom_formats.insert(id, decode_entities(code));
        }
    }
    let fonts = elements(xml, "font")
        .iter()
        .map(|font| {
            let mut object = Map::new();
            object.insert(
                "bl".into(),
                json!(if first_element(&font.inner, "b").is_some() {
                    1
                } else {
                    0
                }),
            );
            object.insert(
                "it".into(),
                json!(if first_element(&font.inner, "i").is_some() {
                    1
                } else {
                    0
                }),
            );
            object.insert(
                "cl".into(),
                json!(if first_element(&font.inner, "strike").is_some() {
                    1
                } else {
                    0
                }),
            );
            object.insert(
                "un".into(),
                json!(if first_element(&font.inner, "u")
                    .is_some_and(|u| attr(&u, "val") != Some("none"))
                {
                    1
                } else {
                    0
                }),
            );
            if let Some(name) =
                first_element(&font.inner, "name").and_then(|x| attr(&x, "val").map(str::to_owned))
            {
                object.insert("ff".into(), Value::String(name));
            }
            if let Some(size) = first_element(&font.inner, "sz")
                .and_then(|x| attr(&x, "val").and_then(|x| x.parse::<f64>().ok()))
            {
                object.insert("fs".into(), json!(size));
            }
            if let Some(color) =
                first_element(&font.inner, "color").and_then(|x| rgb_color(&x.attrs, themes))
            {
                object.insert("fc".into(), Value::String(color));
            }
            object
        })
        .collect();
    let fills = elements(xml, "fill")
        .iter()
        .map(|fill| {
            let pattern = first_element(&fill.inner, "patternFill")?;
            if attr(&pattern, "patternType") != Some("solid") {
                return None;
            }
            first_element(&pattern.inner, "fgColor").and_then(|x| rgb_color(&x.attrs, themes))
        })
        .collect();
    let borders = elements(xml, "border")
        .iter()
        .map(|border| {
            let mut edges: [Option<(u8, String)>; 4] = [None, None, None, None];
            for (index, name) in ["top", "bottom", "left", "right"].iter().enumerate() {
                if let Some(edge) = first_element(&border.inner, name) {
                    if let Some(style) = attr(&edge, "style") {
                        let style_id = match style {
                            "thin" => 1,
                            "hair" => 2,
                            "dotted" => 3,
                            "dashed" => 4,
                            "dashDot" => 5,
                            "dashDotDot" => 6,
                            "double" => 7,
                            "medium" => 8,
                            "mediumDashed" => 9,
                            "mediumDashDot" => 10,
                            "mediumDashDotDot" => 11,
                            "slantDashDot" => 12,
                            "thick" => 13,
                            _ => 1,
                        };
                        let color = first_element(&edge.inner, "color")
                            .and_then(|x| rgb_color(&x.attrs, themes))
                            .unwrap_or_else(|| "#000000".into());
                        edges[index] = Some((style_id, color));
                    }
                }
            }
            edges
        })
        .collect();
    let mut formats = Vec::new();
    let mut font_ids = Vec::new();
    let mut fill_ids = Vec::new();
    let mut border_ids = Vec::new();
    let mut alignments = Vec::new();
    if let Some(xfs) = first_element(xml, "cellXfs") {
        for xf in elements(&xfs.inner, "xf") {
            let id = parse_u32(attr(&xf, "numFmtId")).unwrap_or(0);
            formats.push(
                custom_formats
                    .get(&id)
                    .cloned()
                    .or_else(|| builtin_number_format(id).map(str::to_owned))
                    .unwrap_or_else(|| "General".into()),
            );
            font_ids.push(parse_u32(attr(&xf, "fontId")).unwrap_or(0) as usize);
            fill_ids.push(parse_u32(attr(&xf, "fillId")).unwrap_or(0) as usize);
            border_ids.push(parse_u32(attr(&xf, "borderId")).unwrap_or(0) as usize);
            alignments.push(first_element(&xf.inner, "alignment"));
        }
    }
    // Store indexes transiently in unused object keys consumed immediately below.
    let mut styles = Styles {
        formats,
        fonts,
        fills,
        borders,
    };
    // Encode parallel arrays as a sidecar attached to the struct through a
    // thread-local-free trick is inappropriate; instead serialize them into
    // private wrapper below by returning through a second value in practice.
    // The caller uses parse_cell_xfs directly; this function remains useful for
    // shared resources.
    let _ = (font_ids, fill_ids, border_ids, alignments);
    styles.formats.shrink_to_fit();
    styles
}

struct CellXfs {
    number_formats: Vec<String>,
    font_ids: Vec<usize>,
    fill_ids: Vec<usize>,
    border_ids: Vec<usize>,
    alignments: Vec<Option<Element>>,
}

fn parse_cell_xfs(xml: &str) -> CellXfs {
    let mut custom_formats = HashMap::new();
    for numfmt in elements(xml, "numFmt") {
        if let (Some(id), Some(code)) = (
            parse_u32(attr(&numfmt, "numFmtId")),
            attr(&numfmt, "formatCode"),
        ) {
            custom_formats.insert(id, decode_entities(code));
        }
    }
    let mut result = CellXfs {
        number_formats: Vec::new(),
        font_ids: Vec::new(),
        fill_ids: Vec::new(),
        border_ids: Vec::new(),
        alignments: Vec::new(),
    };
    if let Some(xfs) = first_element(xml, "cellXfs") {
        for xf in elements(&xfs.inner, "xf") {
            let id = parse_u32(attr(&xf, "numFmtId")).unwrap_or(0);
            result.number_formats.push(
                custom_formats
                    .get(&id)
                    .cloned()
                    .or_else(|| builtin_number_format(id).map(str::to_owned))
                    .unwrap_or_else(|| "General".into()),
            );
            result
                .font_ids
                .push(parse_u32(attr(&xf, "fontId")).unwrap_or(0) as usize);
            result
                .fill_ids
                .push(parse_u32(attr(&xf, "fillId")).unwrap_or(0) as usize);
            result
                .border_ids
                .push(parse_u32(attr(&xf, "borderId")).unwrap_or(0) as usize);
            result
                .alignments
                .push(first_element(&xf.inner, "alignment"));
        }
    }
    result
}

fn column_pixels(width: f64) -> u32 {
    (if width < 1.0 {
        width * 12.0
    } else {
        width * 7.0 + 5.0
    })
    .floor() as u32
}

fn unsupported_features(archive: &ZipArchive, sheet_paths: &[String]) -> Vec<String> {
    let mut found = HashSet::new();
    for name in archive.names() {
        if name.starts_with("xl/charts/") {
            found.insert("charts");
        }
        if name.starts_with("xl/media/") {
            found.insert("images");
        }
        if name.starts_with("xl/drawings/") {
            if let Some(bytes) = archive.part(name) {
                if let Ok(xml) = decode_xml(bytes) {
                    if first_element(&xml, "pic").is_some() {
                        found.insert("images");
                    }
                    if first_element(&xml, "sp").is_some() || first_element(&xml, "cxnSp").is_some()
                    {
                        found.insert("shapes");
                    }
                    if first_element(&xml, "graphicFrame").is_some() {
                        found.insert("charts");
                    }
                }
            }
        }
    }
    for path in sheet_paths {
        if let Some(bytes) = archive.part(path) {
            if let Ok(xml) = decode_xml(bytes) {
                if first_element(&xml, "conditionalFormatting").is_some() {
                    found.insert("conditionalFormatting");
                }
            }
        }
    }
    EXCEL_UNSUPPORTED_FEATURES
        .iter()
        .filter(|feature| found.contains(*feature))
        .map(|feature| (*feature).to_owned())
        .collect()
}

/// Convert XLSX OOXML into FortuneSheet-compatible display data.
pub fn convert_xlsx(bytes: &[u8], limits: ExcelLimits) -> Result<ExcelPreview, ExcelPreviewError> {
    let archive = ZipArchive::open(bytes, limits.max_bytes as usize).map_err(archive_invalid)?;
    let workbook_xml = decode_xml(archive.part("xl/workbook.xml").ok_or_else(invalid)?)
        .map_err(archive_invalid)?;
    let rels_xml = decode_xml(
        archive
            .part("xl/_rels/workbook.xml.rels")
            .ok_or_else(invalid)?,
    )
    .map_err(archive_invalid)?;
    let mut relationships = HashMap::new();
    for rel in elements(&rels_xml, "Relationship") {
        if let (Some(id), Some(target)) = (attr(&rel, "Id"), attr(&rel, "Target")) {
            if let Some(part) = resolve_part("xl/workbook.xml", target) {
                relationships.insert(id.to_owned(), part);
            }
        }
    }
    let shared_strings = archive
        .part("xl/sharedStrings.xml")
        .and_then(|bytes| decode_xml(bytes).ok())
        .map(|xml| {
            elements(&xml, "si")
                .iter()
                .map(|si| {
                    if first_element(&si.inner, "t").is_some() {
                        all_text(&si.inner, "t")
                    } else {
                        elements(&si.inner, "r")
                            .iter()
                            .map(|run| all_text(&run.inner, "t"))
                            .collect()
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let themes = theme_colors(&archive);
    let styles_xml = archive
        .part("xl/styles.xml")
        .and_then(|bytes| decode_xml(bytes).ok())
        .unwrap_or_default();
    let styles = parse_styles(&styles_xml, &themes);
    let xfs = parse_cell_xfs(&styles_xml);
    let active_tab = first_element(&workbook_xml, "workbookView")
        .and_then(|view| parse_u32(attr(&view, "activeTab")))
        .unwrap_or(0);
    let sheets_parent = first_element(&workbook_xml, "sheets").ok_or_else(invalid)?;
    let sheet_elements = elements(&sheets_parent.inner, "sheet");
    if sheet_elements.is_empty() {
        return Err(invalid());
    }
    let sheet_paths: Vec<String> = sheet_elements
        .iter()
        .filter_map(|sheet| {
            attr(sheet, "id")
                .and_then(|rid| relationships.get(rid))
                .filter(|path| path.starts_with("xl/worksheets/"))
                .cloned()
        })
        .collect();
    let unsupported_features = unsupported_features(&archive, &sheet_paths);
    let mut result_sheets = Vec::new();
    let mut total_area = 0u64;
    let mut missing_results = 0u64;
    let mut active_assigned = false;
    for (order, sheet_element) in sheet_elements.iter().enumerate() {
        let visible = attr(sheet_element, "state") != Some("hidden")
            && attr(sheet_element, "state") != Some("veryHidden");
        let relationship = attr(sheet_element, "id").ok_or_else(invalid)?;
        let path = relationships.get(relationship).ok_or_else(invalid)?;
        let xml = decode_xml(archive.part(path).ok_or_else(invalid)?).map_err(archive_invalid)?;
        let mut row_count = 1u32;
        let mut column_count = 1u32;
        let mut merge_object = Map::new();
        let mut rowlen = Map::new();
        let mut columnlen = Map::new();
        let mut rowhidden = Map::new();
        let mut colhidden = Map::new();
        let mut border_info = Vec::new();
        let mut celldata = Vec::new();
        let mut merged_master: HashMap<(u32, u32), (u32, u32, u32, u32)> = HashMap::new();

        if let Some(cols) = first_element(&xml, "cols") {
            for col in elements(&cols.inner, "col") {
                let min = parse_u32(attr(&col, "min")).unwrap_or(1) - 1;
                let max = parse_u32(attr(&col, "max")).unwrap_or(min + 1) - 1;
                for index in min..=max.min(min + 255) {
                    if let Some(width) = attr(&col, "width").and_then(|x| x.parse::<f64>().ok()) {
                        if bool_attr(&col, "customWidth") || attr(&col, "width").is_some() {
                            columnlen.insert(index.to_string(), json!(column_pixels(width)));
                        }
                    }
                    if bool_attr(&col, "hidden") {
                        colhidden.insert(index.to_string(), json!(0));
                    }
                    column_count = column_count.max(index + 1);
                }
            }
        }

        if let Some(merge_parent) = first_element(&xml, "mergeCells") {
            for merge in elements(&merge_parent.inner, "mergeCell") {
                let Some(reference) = attr(&merge, "ref") else {
                    continue;
                };
                let Some((start, end)) = reference.split_once(':') else {
                    continue;
                };
                let Some((sr, sc)) = cell_position(start) else {
                    continue;
                };
                let Some((er, ec)) = cell_position(end) else {
                    continue;
                };
                let rs = er - sr + 1;
                let cs = ec - sc + 1;
                row_count = row_count.max(sr + rs);
                column_count = column_count.max(sc + cs);
                merged_master.insert((sr, sc), (sr, sc, rs, cs));
                merge_object.insert(format!("{sr}_{sc}"), json!({"r":sr,"c":sc,"rs":rs,"cs":cs}));
                for r in sr..=er {
                    for c in sc..=ec {
                        if (r, c) != (sr, sc) {
                            merged_master.insert((r, c), (sr, sc, rs, cs));
                        }
                    }
                }
            }
        }

        if let Some(sheet_data) = first_element(&xml, "sheetData") {
            for row_element in elements(&sheet_data.inner, "row") {
                let fallback_row = parse_u32(attr(&row_element, "r")).unwrap_or(1) - 1;
                if let Some(height) = attr(&row_element, "ht").and_then(|x| x.parse::<f64>().ok()) {
                    rowlen.insert(fallback_row.to_string(), json!(height * 96.0 / 72.0));
                }
                if bool_attr(&row_element, "hidden") {
                    rowhidden.insert(fallback_row.to_string(), json!(0));
                }
                let mut next_column = 0u32;
                for cell in elements(&row_element.inner, "c") {
                    let (r, c) = attr(&cell, "r")
                        .and_then(cell_position)
                        .unwrap_or((fallback_row, next_column));
                    next_column = c + 1;
                    row_count = row_count.max(r + 1);
                    column_count = column_count.max(c + 1);
                    let area = row_count as u64 * column_count as u64;
                    if total_area
                        .checked_add(area)
                        .is_none_or(|sum| sum > limits.max_cells)
                    {
                        return Err(too_large());
                    }
                    let style_index = parse_u32(attr(&cell, "s")).unwrap_or(0) as usize;
                    let number_format = xfs
                        .number_formats
                        .get(style_index)
                        .map(String::as_str)
                        .unwrap_or("General");
                    let mut object = Map::new();
                    if let Some(font_id) = xfs.font_ids.get(style_index) {
                        if let Some(font) = styles.fonts.get(*font_id) {
                            for (key, value) in font {
                                object.insert(key.clone(), value.clone());
                            }
                        }
                    }
                    if let Some(fill_id) = xfs.fill_ids.get(style_index) {
                        if let Some(Some(bg)) = styles.fills.get(*fill_id) {
                            object.insert("bg".into(), json!(bg));
                        }
                    }
                    if let Some(Some(alignment)) = xfs.alignments.get(style_index) {
                        if let Some(horizontal) = attr(alignment, "horizontal") {
                            object.insert(
                                "ht".into(),
                                json!(match horizontal {
                                    "center" => 0,
                                    "right" => 2,
                                    _ => 1,
                                }),
                            );
                        }
                        object.insert(
                            "vt".into(),
                            json!(match attr(alignment, "vertical") {
                                Some("top") => 1,
                                Some("middle") | None => 0,
                                Some(_) => 2,
                            }),
                        );
                        object.insert(
                            "tb".into(),
                            json!(if bool_attr(alignment, "wrapText") {
                                "2"
                            } else {
                                "1"
                            }),
                        );
                        match attr(alignment, "textRotation") {
                            Some("255") => {
                                object.insert("tr".into(), json!("3"));
                            }
                            Some(rotation) => {
                                if let Ok(value) = rotation.parse::<i32>() {
                                    object.insert("rt".into(), json!(value));
                                }
                            }
                            None => {}
                        }
                    }
                    let formula = first_element(&cell.inner, "f").map(|f| text_content(&f.inner));
                    if let Some(formula) = formula.filter(|f| !f.is_empty()) {
                        object.insert("f".into(), Value::String(format!("={formula}")));
                    }
                    let value_element = first_element(&cell.inner, "v");
                    let raw_value = value_element.as_ref().map(|v| text_content(&v.inner));
                    match attr(&cell, "t").unwrap_or("n") {
                        "s" => {
                            if let Some(index) =
                                raw_value.as_deref().and_then(|x| x.parse::<usize>().ok())
                            {
                                if let Some(value) = shared_strings.get(index) {
                                    object.insert("v".into(), json!(value));
                                }
                            }
                        }
                        "inlineStr" => {
                            let text = first_element(&cell.inner, "is")
                                .map(|is| all_text(&is.inner, "t"))
                                .unwrap_or_default();
                            object.insert("v".into(), json!(text));
                        }
                        "str" => {
                            if let Some(value) = raw_value {
                                object.insert("v".into(), json!(value));
                            }
                        }
                        "b" => {
                            if let Some(value) = raw_value {
                                object.insert(
                                    "v".into(),
                                    json!(matches!(value.as_str(), "1" | "true" | "TRUE")),
                                );
                            }
                        }
                        "e" => {
                            if let Some(value) = raw_value {
                                object.insert("v".into(), json!(value));
                            }
                        }
                        _ => {
                            if let Some(value) = raw_value {
                                if let Ok(number) = value.parse::<f64>() {
                                    object.insert("v".into(), json!(number));
                                } else {
                                    object.insert("v".into(), json!(value));
                                }
                            }
                        }
                    }
                    if object.contains_key("f") && !object.contains_key("v") {
                        missing_results += 1;
                    }
                    let merged = merged_master.get(&(r, c)).copied();
                    if let Some((mr, mc, _, _)) = merged {
                        object.insert("mc".into(), json!({"r":mr,"c":mc}));
                    }
                    let mut formatted = format_cell(object, number_format);
                    if let Some((mr, mc, _, _)) = merged {
                        if (r, c) != (mr, mc) {
                            formatted.remove("v");
                            formatted.remove("m");
                            formatted.remove("f");
                        }
                    }
                    celldata.push(ExcelCellData {
                        r,
                        c,
                        v: Value::Object(formatted),
                    });
                    if let Some(border_id) = xfs.border_ids.get(style_index) {
                        if let Some(edges) = styles.borders.get(*border_id) {
                            if edges.iter().any(Option::is_some) {
                                let mut value = Map::new();
                                value.insert("row_index".into(), json!(r));
                                value.insert("col_index".into(), json!(c));
                                for (edge, key) in edges.iter().zip(["t", "b", "l", "r"]) {
                                    if let Some((style, color)) = edge {
                                        value.insert(
                                            key.into(),
                                            json!({"style":style,"color":color}),
                                        );
                                    }
                                }
                                border_info
                                    .push(json!({"rangeType":"cell","value":Value::Object(value)}));
                            }
                        }
                    }
                }
            }
        }
        let sheet_area = row_count as u64 * column_count as u64;
        total_area = total_area.checked_add(sheet_area).ok_or_else(too_large)?;
        if total_area > limits.max_cells {
            return Err(too_large());
        }
        let mut config = Map::new();
        config.insert("merge".into(), Value::Object(merge_object));
        config.insert("rowlen".into(), Value::Object(rowlen));
        config.insert("columnlen".into(), Value::Object(columnlen));
        config.insert("rowhidden".into(), Value::Object(rowhidden));
        config.insert("colhidden".into(), Value::Object(colhidden));
        config.insert("borderInfo".into(), Value::Array(border_info));
        let config = Value::Object(config);
        let selected = order as u32 == active_tab || (!active_assigned && visible);
        active_assigned |= visible && selected;
        let view = first_element(&xml, "sheetView");
        let show_grid_lines = view
            .as_ref()
            .is_none_or(|view| attr(view, "showGridLines") != Some("0"));
        let mut sheet = ExcelSheet {
            id: attr(sheet_element, "sheetId")
                .map(str::to_owned)
                .unwrap_or_else(|| (order + 1).to_string()),
            name: attr(sheet_element, "name").unwrap_or("Sheet").to_owned(),
            order: order as u32,
            status: if visible && selected { 1 } else { 0 },
            hide: if visible { 0 } else { 1 },
            row: row_count,
            column: column_count,
            config: config.clone(),
            celldata,
            luckysheet_select_save: initial_selection(&config),
            show_grid_lines: Some(show_grid_lines),
        };
        // Optional FortuneSheet fields remain in config-adjacent JSON because
        // the platform-neutral struct mirrors the fields used by the adapter.
        if let Some(format) = first_element(&xml, "sheetFormatPr") {
            if let Some(height) =
                attr(&format, "defaultRowHeight").and_then(|x| x.parse::<f64>().ok())
            {
                sheet.config["defaultRowHeight"] = json!(height * 96.0 / 72.0);
            }
            if let Some(width) =
                attr(&format, "defaultColWidth").and_then(|x| x.parse::<f64>().ok())
            {
                sheet.config["defaultColWidth"] = json!(column_pixels(width));
            }
        }
        if let Some(view) = view {
            if let Some(pane) = first_element(&view.inner, "pane") {
                if attr(&pane, "state") == Some("frozen") {
                    let x = parse_u32(attr(&pane, "xSplit")).unwrap_or(0);
                    let y = parse_u32(attr(&pane, "ySplit")).unwrap_or(0);
                    if x != 0 || y != 0 {
                        sheet.config["frozen"] = json!({
                            "type": if x != 0 && y != 0 { "rangeBoth" } else if y != 0 { "rangeRow" } else { "rangeColumn" },
                            "range": {"row_focus": y.saturating_sub(1), "column_focus": x.saturating_sub(1)}
                        });
                    }
                }
            }
        }
        result_sheets.push(sheet);
    }
    if !result_sheets.iter().any(|sheet| sheet.hide == 0) {
        return Err(invalid());
    }
    Ok(ExcelPreview {
        sheets: result_sheets,
        missing_results,
        unsupported_features,
    })
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn cell_references_and_xml_scanning_use_local_names() {
        assert_eq!(cell_position("BC42"), Some((41, 54)));
        assert_eq!(a1_reference(41, 54), "BC42");
        let xml = r#"<x:c r="A1" t="s"><x:v>0</x:v></x:c>"#;
        let c = first_element(xml, "c").unwrap();
        assert_eq!(attr(&c, "r"), Some("A1"));
        assert_eq!(element_text(&c.inner, "v").as_deref(), Some("0"));
    }

    fn stored_zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, content) in entries {
            let name = name.as_bytes();
            let content = content.as_bytes();
            let offset = out.len() as u32;
            out.extend_from_slice(&0x04034b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(content);
            central.extend_from_slice(&0x02014b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let central_offset = out.len() as u32;
        let central_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x06054b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&central_size.to_le_bytes());
        out.extend_from_slice(&central_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn xlsx_values_formulas_merges_layout_and_features_are_converted() {
        let zip = stored_zip(&[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="urn:r"><bookViews><workbookView activeTab="0"/></bookViews><sheets><sheet name="Data" sheetId="7" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/sharedStrings.xml",
                r#"<sst><si><t>Hello</t></si><si><r><t>Rich</t></r><r><t> text</t></r></si></sst>"#,
            ),
            (
                "xl/styles.xml",
                r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><fonts count="2"><font><sz val="11"/></font><font><b/><color rgb="FF112233"/></font></fonts><fills count="2"><fill/><fill><patternFill patternType="solid"><fgColor rgb="FFFFEE00"/></patternFill></fill></fills><borders count="1"><border/></borders><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="164" fontId="1" fillId="1"><alignment horizontal="center" vertical="top" wrapText="1"/></xf></cellXfs></styleSheet>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetPr/><sheetFormatPr defaultRowHeight="15" defaultColWidth="9"/><sheetViews><sheetView showGridLines="0"><pane xSplit="1" ySplit="2" state="frozen"/></sheetView></sheetViews><cols><col min="2" max="2" width="12.5" customWidth="1" hidden="1"/></cols><sheetData><row r="1" ht="20" hidden="1"><c r="A1" t="s"><v>0</v></c><c r="B1" s="1"><v>45352</v></c><c r="C1"><f>A1*2</f></c><c r="D1" s="1"><v>45352</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>inline</t></is></c><c r="B2" t="b"><v>1</v></c></row></sheetData><mergeCells><mergeCell ref="A1:B1"/></mergeCells><conditionalFormatting sqref="A1:B2"/></worksheet>"#,
            ),
            ("xl/media/image1.png", "x"),
        ]);
        let preview = convert_xlsx(
            &zip,
            ExcelLimits {
                max_bytes: 1 << 20,
                max_cells: 1000,
                timeout_ms: 1000,
            },
        )
        .unwrap();
        assert_eq!(preview.missing_results, 1);
        assert_eq!(
            preview.unsupported_features,
            vec!["images", "conditionalFormatting"]
        );
        let sheet = &preview.sheets[0];
        assert_eq!(sheet.id, "7");
        assert_eq!(sheet.name, "Data");
        assert_eq!(sheet.status, 1);
        assert_eq!(sheet.show_grid_lines, Some(false));
        assert_eq!(
            sheet.config["merge"]["0_0"],
            json!({"r":0,"c":0,"rs":1,"cs":2})
        );
        assert_eq!(sheet.config["rowhidden"]["0"], json!(0));
        assert_eq!(sheet.config["colhidden"]["1"], json!(0));
        assert_eq!(sheet.config["frozen"]["type"], json!("rangeBoth"));
        let a1 = &sheet
            .celldata
            .iter()
            .find(|x| x.r == 0 && x.c == 0)
            .unwrap()
            .v;
        assert_eq!(a1["v"], json!("Hello"));
        assert_eq!(a1["mc"], json!({"r":0,"c":0}));
        let b1 = &sheet
            .celldata
            .iter()
            .find(|x| x.r == 0 && x.c == 1)
            .unwrap()
            .v;
        assert!(
            !b1.as_object().unwrap().contains_key("m"),
            "covered merge member drops display text"
        );
        assert_eq!(b1["bl"], json!(1));
        assert_eq!(b1["bg"], json!("#FFEE00"));
        assert_eq!(b1["ht"], json!(0));
        assert_eq!(b1["tb"], json!("2"));
        assert!(
            !b1.as_object().unwrap().contains_key("v"),
            "covered merge member drops its cache"
        );
        let d1 = &sheet
            .celldata
            .iter()
            .find(|x| x.r == 0 && x.c == 3)
            .unwrap()
            .v;
        assert_eq!(d1["m"], json!("2024-03-01"));
        let c1 = &sheet
            .celldata
            .iter()
            .find(|x| x.r == 0 && x.c == 2)
            .unwrap()
            .v;
        assert_eq!(c1["f"], json!("=A1*2"));
        let b2 = &sheet
            .celldata
            .iter()
            .find(|x| x.r == 1 && x.c == 1)
            .unwrap()
            .v;
        assert_eq!(b2["v"], json!(true));
    }

    #[test]
    fn entities_are_decoded_and_numeric_references_are_unicode_scalar_values() {
        assert_eq!(decode_entities("a&amp;b&#x4e2d;&#65;"), "a&b中A");
    }
}
