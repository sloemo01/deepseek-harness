//! XLSX parsing and FortuneSheet conversion without UI or file-service dependencies.

use std::collections::{BTreeMap, HashMap};

use dsh_prelude::serde_json::{Number, Value};

use super::model::{
    BorderEdge, BorderInfo, BorderValue, Cell, CellContentType, CellData, ExcelFailureCode,
    ExcelLimits, ExcelPreview, ExcelPreviewError, Frozen, FrozenRange, MergeRange, RichTextSegment,
    Selection, Sheet, SheetConfig, format_cell, initial_selection, ordered_features,
};
use super::xlsx_archive::XlsxPreviewArchive;
use super::xml::{XmlEvent, decode_xml, parse_xml, resolve_part};
use super::zip::entries_map;

const BORDER_STYLES: &[(&str, u8)] = &[
    ("thin", 1),
    ("hair", 2),
    ("dotted", 3),
    ("dashed", 4),
    ("dashDot", 5),
    ("dashDotDot", 6),
    ("double", 7),
    ("medium", 8),
    ("mediumDashed", 9),
    ("mediumDashDot", 10),
    ("mediumDashDotDot", 11),
    ("slantDashDot", 12),
    ("thick", 13),
];
const THEME_ORDER: &[&str] = &[
    "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

fn invalid<T>(message: impl Into<String>) -> Result<T, ExcelPreviewError> {
    Err(ExcelPreviewError::invalid(message))
}

fn number(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// Decode an XLSX into display cells, omitting drawings and retaining formulas without recalculation.
pub fn convert_xlsx(bytes: &[u8], limits: ExcelLimits) -> Result<ExcelPreview, ExcelPreviewError> {
    if bytes.len() > limits.max_bytes {
        return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
    }
    let mut archive = XlsxPreviewArchive::new(bytes)
        .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let unsupported = archive.unsupported_features.clone();
    let entries = archive.entries().to_vec();
    let parts = entries_map(&entries);
    let part = |path: &str| -> Result<&[u8], ExcelPreviewError> {
        parts
            .get(path)
            .copied()
            .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))
    };
    let root_rels_xml = xml_text(part("_rels/.rels")?)?;
    let root_rels = parse_relationships(&root_rels_xml)?;
    let workbook_relationships: Vec<_> = root_rels
        .iter()
        .filter(|relationship| {
            relationship.kind.ends_with("/officeDocument") && relationship.target_mode != "External"
        })
        .collect();
    if workbook_relationships.len() != 1 {
        return invalid("XLSX must have one officeDocument relationship");
    }
    let workbook_path = resolve_part("", &workbook_relationships[0].target)
        .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let workbook_xml = xml_text(part(&workbook_path)?)?;
    let workbook_rels_path = relationships_path(&workbook_path);
    let workbook_rels = parse_relationships(&xml_text(part(&workbook_rels_path)?)?)?;
    let sheets_declaration = parse_workbook_sheets(&workbook_xml)?;
    if sheets_declaration.is_empty() || !sheets_declaration.iter().any(|sheet| sheet.visible) {
        return Err(ExcelPreviewError::new(ExcelFailureCode::Invalid));
    }

    let shared_strings = if let Some(bytes) = parts.get("xl/sharedStrings.xml") {
        parse_shared_strings(&xml_text(bytes)?)?
    } else {
        Vec::new()
    };
    let styles = if let Some(bytes) = parts.get("xl/styles.xml") {
        parse_styles(&xml_text(bytes)?)?
    } else {
        StyleTable::default()
    };
    let themes = parts
        .get("xl/theme/theme1.xml")
        .and_then(|bytes| xml_text(bytes).ok())
        .and_then(|xml| theme_colors(&xml).ok())
        .unwrap_or_default();

    let mut area = 0usize;
    let mut missing_results = 0usize;
    let mut active = false;
    let mut sheets = Vec::new();
    for (order, declaration) in sheets_declaration.iter().enumerate() {
        let relationship = workbook_rels
            .iter()
            .find(|relationship| relationship.id == declaration.relationship_id)
            .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
        if relationship.target_mode == "External" {
            return Err(ExcelPreviewError::new(ExcelFailureCode::Invalid));
        }
        let sheet_path = resolve_part(&workbook_path, &relationship.target)
            .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
        let sheet_xml = xml_text(part(&sheet_path)?)?;
        let mut parsed = parse_worksheet(
            &sheet_xml,
            &shared_strings,
            &styles,
            &themes,
            declaration,
            order,
            &mut active,
        )?;
        let sheet_area = checked_area(parsed.row, parsed.column, area, limits)?;
        area += sheet_area;
        missing_results += parsed.missing_results;
        parsed.sheet.row = parsed.row;
        parsed.sheet.column = parsed.column;
        sheets.push(parsed.sheet);
    }
    // Drawing removal and feature discovery happen before parsing in the TypeScript adapter.
    // Scanning can only add notices, never remove cell content, so retaining the archive scan
    // result here preserves the externally visible ordering contract.
    let mut scanned = unsupported;
    if scanned.is_empty() {
        let mut copy = XlsxPreviewArchive::new(bytes)
            .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
        let _ = copy.without_drawings();
        scanned = copy.unsupported_features;
    }
    Ok(ExcelPreview {
        sheets,
        missing_results,
        unsupported_features: ordered_features(&scanned),
    })
}

fn checked_area(
    row: usize,
    column: usize,
    existing: usize,
    limits: ExcelLimits,
) -> Result<usize, ExcelPreviewError> {
    let sheet_area = row
        .checked_mul(column)
        .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::TooLarge))?;
    let combined = existing
        .checked_add(sheet_area)
        .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::TooLarge))?;
    if combined > limits.max_cells {
        return Err(ExcelPreviewError::new(ExcelFailureCode::TooLarge));
    }
    Ok(sheet_area)
}

fn xml_text(bytes: &[u8]) -> Result<String, ExcelPreviewError> {
    decode_xml(bytes).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))
}

#[derive(Clone, Debug)]
pub(crate) struct Relationship {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub target_mode: String,
}

pub(crate) fn parse_relationships(xml: &str) -> Result<Vec<Relationship>, ExcelPreviewError> {
    let events = parse_xml(xml).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let mut relationships = Vec::new();
    for event in events {
        let XmlEvent::Start {
            name, attributes, ..
        } = event
        else {
            continue;
        };
        if name != "Relationship" {
            continue;
        }
        relationships.push(Relationship {
            id: attributes
                .get("Id")
                .or_else(|| attributes.get("id"))
                .cloned()
                .unwrap_or_default(),
            kind: attributes.get("Type").cloned().unwrap_or_default(),
            target: attributes
                .get("Target")
                .cloned()
                .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?,
            target_mode: attributes.get("TargetMode").cloned().unwrap_or_default(),
        });
    }
    Ok(relationships)
}

fn relationships_path(part: &str) -> String {
    let (directory, file) = part.rsplit_once('/').unwrap_or(("", part));
    if directory.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{directory}/_rels/{file}.rels")
    }
}

#[derive(Clone, Debug)]
struct SheetDeclaration {
    name: String,
    id: String,
    relationship_id: String,
    visible: bool,
}

fn parse_workbook_sheets(xml: &str) -> Result<Vec<SheetDeclaration>, ExcelPreviewError> {
    let events = parse_xml(xml).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let mut sheets = Vec::new();
    for event in events {
        let XmlEvent::Start {
            name, attributes, ..
        } = event
        else {
            continue;
        };
        if name != "sheet" {
            continue;
        }
        sheets.push(SheetDeclaration {
            name: attributes
                .get("name")
                .cloned()
                .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?,
            id: attributes.get("sheetId").cloned().unwrap_or_default(),
            relationship_id: attributes
                .get("id")
                .cloned()
                .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?,
            visible: attributes
                .get("state")
                .is_none_or(|state| state == "visible"),
        });
    }
    Ok(sheets)
}

#[derive(Clone, Debug, Default)]
struct SharedString {
    text: String,
    runs: Vec<RichTextSegment>,
}

fn parse_shared_strings(xml: &str) -> Result<Vec<SharedString>, ExcelPreviewError> {
    let events = parse_xml(xml).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let mut strings = Vec::new();
    let mut current: Option<SharedString> = None;
    let mut current_run: Option<RichTextSegment> = None;
    let mut in_run_properties = false;
    let mut in_text = false;
    for event in events {
        match event {
            XmlEvent::Start {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "si" => current = Some(SharedString::default()),
                "r" if current.is_some() => current_run = Some(RichTextSegment::default()),
                "rPr" if current_run.is_some() => in_run_properties = true,
                "b" if in_run_properties => set_flag(&mut current_run, |run| run.bl = Some(1)),
                "i" if in_run_properties => set_flag(&mut current_run, |run| run.it = Some(1)),
                "strike" if in_run_properties => set_flag(&mut current_run, |run| run.cl = Some(1)),
                "u" if in_run_properties => set_flag(&mut current_run, |run| run.un = Some(1)),
                "rFont" if in_run_properties => {
                    if let Some(run) = current_run.as_mut() {
                        run.ff = attributes.get("val").cloned();
                    }
                }
                "sz" if in_run_properties => {
                    if let Some(run) = current_run.as_mut() {
                        run.fs = attributes.get("val").and_then(|value| value.parse().ok());
                    }
                }
                "color" if in_run_properties => {
                    if let Some(run) = current_run.as_mut() {
                        run.fc = attributes
                            .get("rgb")
                            .and_then(|rgb| rgb.get(rgb.len().saturating_sub(6)..))
                            .map(|rgb| format!("#{rgb}"));
                    }
                }
                "t" if current.is_some() => {
                    in_text = true;
                    if self_closing {
                        in_text = false;
                    }
                }
                _ => {}
            },
            XmlEvent::End { name } => match name.as_str() {
                "t" => in_text = false,
                "rPr" => in_run_properties = false,
                "r" => {
                    if let (Some(item), Some(run)) = (current.as_mut(), current_run.take()) {
                        item.runs.push(run);
                    }
                }
                "si" => {
                    if let Some(mut item) = current.take() {
                        if item.runs.is_empty() && !item.text.is_empty() {
                            item.runs.push(RichTextSegment {
                                v: item.text.clone(),
                                ..RichTextSegment::default()
                            });
                        }
                        strings.push(item);
                    }
                }
                _ => {}
            },
            XmlEvent::Text(text) | XmlEvent::CData(text) => {
                if !in_text {
                    continue;
                }
                if let Some(run) = current_run.as_mut() {
                    run.v.push_str(&text);
                }
                if let Some(item) = current.as_mut() {
                    item.text.push_str(&text);
                }
            }
        }
    }
    Ok(strings)
}

fn set_flag(run: &mut Option<RichTextSegment>, write: impl Fn(&mut RichTextSegment)) {
    if let Some(run) = run.as_mut() {
        write(run);
    }
}

#[derive(Clone, Debug, Default)]
struct ColorRef {
    rgb: Option<String>,
    theme: Option<usize>,
    tint: f64,
}

#[derive(Clone, Debug, Default)]
struct FontStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    name: Option<String>,
    size: Option<f64>,
    color: Option<ColorRef>,
}

#[derive(Clone, Debug, Default)]
struct FillStyle {
    solid: bool,
    color: Option<ColorRef>,
}

#[derive(Clone, Debug, Default)]
struct AlignmentStyle {
    horizontal: Option<String>,
    vertical: Option<String>,
    wrap_text: bool,
    text_rotation: Option<f64>,
    vertical_text: bool,
}

#[derive(Clone, Debug, Default)]
struct BorderSide {
    style: Option<String>,
    color: Option<ColorRef>,
}

#[derive(Clone, Debug, Default)]
struct BorderStyleSet {
    top: BorderSide,
    bottom: BorderSide,
    left: BorderSide,
    right: BorderSide,
}

#[derive(Clone, Debug, Default)]
struct XfStyle {
    num_fmt_id: usize,
    font_id: usize,
    fill_id: usize,
    border_id: usize,
    alignment: AlignmentStyle,
}

#[derive(Clone, Debug)]
struct StyleTable {
    num_fmts: HashMap<usize, String>,
    fonts: Vec<FontStyle>,
    fills: Vec<FillStyle>,
    borders: Vec<BorderStyleSet>,
    xfs: Vec<XfStyle>,
}

impl Default for StyleTable {
    fn default() -> Self {
        Self {
            num_fmts: HashMap::new(),
            fonts: vec![FontStyle::default()],
            fills: vec![FillStyle::default()],
            borders: vec![BorderStyleSet::default()],
            xfs: vec![XfStyle::default()],
        }
    }
}

fn parse_styles(xml: &str) -> Result<StyleTable, ExcelPreviewError> {
    let events = parse_xml(xml).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let mut table = StyleTable {
        num_fmts: HashMap::new(),
        fonts: Vec::new(),
        fills: Vec::new(),
        borders: Vec::new(),
        xfs: Vec::new(),
    };
    let mut section = "";
    let mut font: Option<FontStyle> = None;
    let mut fill: Option<FillStyle> = None;
    let mut in_pattern = false;
    let mut border: Option<BorderStyleSet> = None;
    let mut side: Option<(&'static str, BorderSide)> = None;
    let mut xf: Option<XfStyle> = None;
    for event in events {
        match event {
            XmlEvent::Start {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "numFmts" | "fonts" | "fills" | "borders" | "cellXfs" => {
                    section = match name.as_str() {
                        "numFmts" => "numFmts",
                        "fonts" => "fonts",
                        "fills" => "fills",
                        "borders" => "borders",
                        _ => "cellXfs",
                    }
                }
                "numFmt" if section == "numFmts" => {
                    let id = attributes
                        .get("numFmtId")
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    if let Some(code) = attributes.get("formatCode") {
                        table.num_fmts.insert(id, code.clone());
                    }
                }
                "font" if section == "fonts" => font = Some(FontStyle::default()),
                "b" if font.is_some() => font.as_mut().unwrap().bold = true,
                "i" if font.is_some() => font.as_mut().unwrap().italic = true,
                "strike" if font.is_some() => font.as_mut().unwrap().strike = true,
                "u" if font.is_some() => font.as_mut().unwrap().underline = true,
                "name" if font.is_some() => {
                    font.as_mut().unwrap().name = attributes.get("val").cloned()
                }
                "sz" if font.is_some() => {
                    font.as_mut().unwrap().size =
                        attributes.get("val").and_then(|value| value.parse().ok())
                }
                "color" => {
                    let color = parse_color(&attributes);
                    if let Some(font) = font.as_mut() {
                        font.color = Some(color.clone());
                    }
                    if let Some(fill) = fill.as_mut() {
                        fill.color = Some(color.clone());
                    }
                    if let Some((_, active_side)) = side.as_mut() {
                        active_side.color = Some(color);
                    }
                }
                "fill" if section == "fills" => fill = Some(FillStyle::default()),
                "patternFill" if fill.is_some() => {
                    in_pattern = true;
                    if attributes
                        .get("patternType")
                        .is_some_and(|value| value == "solid")
                    {
                        fill.as_mut().unwrap().solid = true;
                    }
                }
                "fgColor" if in_pattern => {
                    if let Some(fill) = fill.as_mut() {
                        fill.color = Some(parse_color(&attributes));
                    }
                }
                "border" if section == "borders" => border = Some(BorderStyleSet::default()),
                "top" | "bottom" | "left" | "right" if border.is_some() => {
                    let mut active = BorderSide::default();
                    active.style = attributes.get("style").cloned();
                    side = Some((
                        match name.as_str() {
                            "top" => "top",
                            "bottom" => "bottom",
                            "left" => "left",
                            _ => "right",
                        },
                        active,
                    ));
                }
                "xf" if section == "cellXfs" => {
                    let value = XfStyle {
                        num_fmt_id: attributes
                            .get("numFmtId")
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(0),
                        font_id: attributes
                            .get("fontId")
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(0),
                        fill_id: attributes
                            .get("fillId")
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(0),
                        border_id: attributes
                            .get("borderId")
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(0),
                        alignment: AlignmentStyle::default(),
                    };
                    table.xfs.push(value.clone());
                    xf = Some(value);
                    if self_closing {
                        xf = None;
                    }
                }
                "alignment" if xf.is_some() => {
                    let index = table.xfs.len().saturating_sub(1);
                    let alignment = &mut table.xfs[index].alignment;
                    alignment.horizontal = attributes.get("horizontal").cloned();
                    alignment.vertical = attributes.get("vertical").cloned();
                    alignment.wrap_text = attributes
                        .get("wrapText")
                        .is_some_and(|value| value == "1" || value == "true");
                    alignment.vertical_text = attributes
                        .get("textRotation")
                        .is_some_and(|value| value == "255" || value == "vertical");
                    alignment.text_rotation = attributes
                        .get("textRotation")
                        .and_then(|value| value.parse::<f64>().ok())
                        .filter(|_| !alignment.vertical_text);
                }
                _ => {}
            },
            XmlEvent::End { name } => match name.as_str() {
                "numFmts" | "fonts" | "fills" | "borders" | "cellXfs" => section = "",
                "font" => {
                    if let Some(font) = font.take() {
                        table.fonts.push(font);
                    }
                }
                "patternFill" => in_pattern = false,
                "fill" => {
                    if let Some(fill) = fill.take() {
                        table.fills.push(fill);
                    }
                }
                "top" | "bottom" | "left" | "right" => {
                    if let (Some(border), Some((which, active))) = (border.as_mut(), side.take()) {
                        match which {
                            "top" => border.top = active,
                            "bottom" => border.bottom = active,
                            "left" => border.left = active,
                            _ => border.right = active,
                        }
                    }
                }
                "border" => {
                    if let Some(border) = border.take() {
                        table.borders.push(border);
                    }
                }
                "xf" => xf = None,
                _ => {}
            },
            XmlEvent::Text(_) | XmlEvent::CData(_) => {}
        }
    }
    if table.fonts.is_empty() {
        table.fonts.push(FontStyle::default());
    }
    if table.fills.is_empty() {
        table.fills.push(FillStyle::default());
    }
    if table.borders.is_empty() {
        table.borders.push(BorderStyleSet::default());
    }
    if table.xfs.is_empty() {
        table.xfs.push(XfStyle::default());
    }
    Ok(table)
}

fn parse_color(attributes: &HashMap<String, String>) -> ColorRef {
    ColorRef {
        rgb: attributes
            .get("rgb")
            .map(|value| value[value.len().saturating_sub(6)..].to_owned()),
        theme: attributes.get("theme").and_then(|value| value.parse().ok()),
        tint: attributes
            .get("tint")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0),
    }
}

fn color_of(color: Option<&ColorRef>, themes: &[Option<String>]) -> Option<String> {
    let color = color?;
    let rgb = color.rgb.clone().or_else(|| {
        color
            .theme
            .and_then(|theme| themes.get(theme).cloned().flatten())
    })?;
    if rgb.len() != 6 || !rgb.chars().all(|character| character.is_ascii_hexdigit()) {
        return None;
    }
    if color.tint == 0.0 {
        return Some(format!("#{rgb}"));
    }
    let mut out = String::from("#");
    for offset in [0, 2, 4] {
        let channel = u8::from_str_radix(&rgb[offset..offset + 2], 16).ok()? as f64;
        let value = if color.tint < 0.0 {
            channel * (1.0 + color.tint)
        } else {
            channel * (1.0 - color.tint) + 255.0 * color.tint
        };
        out.push_str(&format!("{:02x}", value.round().clamp(0.0, 255.0) as u8));
    }
    Some(out)
}

fn theme_colors(xml: &str) -> Result<Vec<Option<String>>, ExcelPreviewError> {
    let events = parse_xml(xml).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let mut result: Vec<Option<String>> = vec![None; THEME_ORDER.len()];
    let mut current: Option<usize> = None;
    for event in events {
        match event {
            XmlEvent::Start {
                name, attributes, ..
            } => {
                if let Some(index) = THEME_ORDER.iter().position(|theme| *theme == name) {
                    current = Some(index);
                } else if name == "srgbClr" {
                    if let (Some(index), Some(value)) = (current, attributes.get("val")) {
                        result[index] = Some(value.clone());
                    }
                } else if name == "sysClr" {
                    if let (Some(index), Some(value)) = (current, attributes.get("lastClr")) {
                        result[index] = Some(value.clone());
                    }
                }
            }
            XmlEvent::End { name } => {
                if THEME_ORDER.contains(&name.as_str()) {
                    current = None;
                }
            }
            XmlEvent::Text(_) | XmlEvent::CData(_) => {}
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, Default)]
struct RawCell {
    reference: String,
    kind: String,
    style: usize,
    formula: String,
    value: String,
    inline: String,
    has_value: bool,
}

struct ParsedWorksheet {
    sheet: Sheet,
    row: usize,
    column: usize,
    missing_results: usize,
}

fn parse_worksheet(
    xml: &str,
    shared_strings: &[SharedString],
    styles: &StyleTable,
    themes: &[Option<String>],
    declaration: &SheetDeclaration,
    order: usize,
    active_seen: &mut bool,
) -> Result<ParsedWorksheet, ExcelPreviewError> {
    let events = parse_xml(xml).map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
    let mut cells: BTreeMap<(usize, usize), CellData> = BTreeMap::new();
    let mut merges = Vec::new();
    let mut config = SheetConfig::default();
    let mut max_row = 1usize;
    let mut max_column = 1usize;
    let mut current_row: Option<(usize, bool, bool)> = None;
    let mut current_cell: Option<RawCell> = None;
    let mut capture = "";
    let mut in_inline = false;
    let mut show_grid_lines = true;
    let mut freeze: Option<(f64, f64)> = None;
    let mut default_row_height = None;
    let mut default_col_width = None;
    let mut row_counter = 0usize;
    for event in events {
        match event {
            XmlEvent::Start {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "sheetPr" => {}
                "dimension" => {
                    if let Some(reference) = attributes.get("ref") {
                        if let Some((_, end)) = parse_range(reference) {
                            max_row = max_row.max(end.0 + 1);
                            max_column = max_column.max(end.1 + 1);
                        }
                    }
                }
                "sheetView" => {
                    show_grid_lines = attributes
                        .get("showGridLines")
                        .is_none_or(|value| value != "0" && value != "false");
                }
                "pane" => {
                    let x = attributes
                        .get("xSplit")
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0.0);
                    let y = attributes
                        .get("ySplit")
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0.0);
                    if attributes
                        .get("state")
                        .is_some_and(|state| state == "frozen")
                        && (x != 0.0 || y != 0.0)
                    {
                        freeze = Some((x, y));
                    }
                }
                "sheetFormatPr" => {
                    default_row_height = attributes
                        .get("defaultRowHeight")
                        .and_then(|value| value.parse::<f64>().ok())
                        .map(|value| value * 96.0 / 72.0);
                    default_col_width = attributes
                        .get("defaultColWidth")
                        .and_then(|value| value.parse::<f64>().ok())
                        .map(column_pixels);
                }
                "col" => {
                    let min = attributes
                        .get("min")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1)
                        - 1;
                    let max = attributes
                        .get("max")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(min + 1)
                        - 1;
                    max_column = max_column.max(max + 1);
                    for column in min..=max {
                        if let Some(width) = attributes
                            .get("width")
                            .and_then(|value| value.parse::<f64>().ok())
                        {
                            config.columnlen.insert(column, column_pixels(width));
                        }
                        if truthy(attributes.get("hidden")) {
                            config.colhidden.insert(column, 0);
                        }
                    }
                }
                "row" => {
                    row_counter += 1;
                    let r = attributes
                        .get("r")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(row_counter)
                        .saturating_sub(1);
                    max_row = max_row.max(r + 1);
                    if let Some(height) = attributes
                        .get("ht")
                        .and_then(|value| value.parse::<f64>().ok())
                    {
                        config.rowlen.insert(r, height * 96.0 / 72.0);
                    }
                    if truthy(attributes.get("hidden")) {
                        config.rowhidden.insert(r, 0);
                    }
                    current_row = Some((r, true, self_closing));
                    if self_closing {
                        current_row = None;
                    }
                }
                "c" if current_row.is_some() => {
                    let reference = attributes.get("r").cloned().unwrap_or_default();
                    let cell = RawCell {
                        reference,
                        kind: attributes.get("t").cloned().unwrap_or_else(|| "n".into()),
                        style: attributes
                            .get("s")
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(0),
                        ..RawCell::default()
                    };
                    if self_closing {
                        finish_cell(
                            cell,
                            shared_strings,
                            styles,
                            themes,
                            &mut cells,
                            &mut max_row,
                            &mut max_column,
                        )?;
                    } else {
                        current_cell = Some(cell);
                    }
                }
                "f" if current_cell.is_some() => capture = "formula",
                "v" if current_cell.is_some() => capture = "value",
                "is" if current_cell.is_some() => in_inline = true,
                "t" if current_cell.is_some() && in_inline => capture = "inline",
                "mergeCell" => {
                    if let Some(reference) = attributes.get("ref") {
                        if let Some((start, end)) = parse_range(reference) {
                            merges.push((start, end));
                            max_row = max_row.max(end.0 + 1);
                            max_column = max_column.max(end.1 + 1);
                        }
                    }
                }
                _ => {}
            },
            XmlEvent::End { name } => match name.as_str() {
                "f" | "v" | "t" => capture = "",
                "is" => in_inline = false,
                "c" => {
                    if let Some(cell) = current_cell.take() {
                        finish_cell(
                            cell,
                            shared_strings,
                            styles,
                            themes,
                            &mut cells,
                            &mut max_row,
                            &mut max_column,
                        )?;
                    }
                }
                "row" => current_row = None,
                _ => {}
            },
            XmlEvent::Text(text) | XmlEvent::CData(text) => {
                if let Some(cell) = current_cell.as_mut() {
                    match capture {
                        "formula" => cell.formula.push_str(&text),
                        "value" => {
                            cell.value.push_str(&text);
                            cell.has_value = true;
                        }
                        "inline" => cell.inline.push_str(&text),
                        _ => {}
                    }
                }
            }
        }
    }

    for (start, end) in merges {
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
    // MergeRange itself carries the spans in config; the master cell reference only carries origin.
    let mut missing_results = cells
        .values()
        .filter(|cell| cell.v.f.is_some() && cell.v.v.is_none())
        .count();
    for cell in cells.values_mut() {
        if cell.v.f.is_some() && cell.v.v.is_none() {
            missing_results += 0;
        }
    }
    within_bounds(&mut config.rowlen, max_row);
    within_bounds(&mut config.rowhidden, max_row);
    within_bounds(&mut config.columnlen, max_column);
    within_bounds(&mut config.colhidden, max_column);
    let visible = declaration.visible;
    let status = if visible && !*active_seen { 1 } else { 0 };
    if visible {
        *active_seen = true;
    }
    let frozen = freeze.map(|(x, y)| Frozen {
        kind: if x != 0.0 && y != 0.0 {
            "rangeBoth".into()
        } else if y != 0.0 {
            "rangeRow".into()
        } else {
            "rangeColumn".into()
        },
        range: FrozenRange {
            row_focus: y as i32 - 1,
            column_focus: x as i32 - 1,
        },
    });
    let mut sheet = Sheet {
        id: declaration.id.clone(),
        name: declaration.name.clone(),
        order,
        status,
        hide: if visible { 0 } else { 1 },
        row: max_row,
        column: max_column,
        config: config.clone(),
        celldata: cells.into_values().collect(),
        show_grid_lines,
        default_row_height,
        default_col_width,
        frozen,
        luckysheet_select_save: Some(initial_selection(&config)),
    };
    sheet.celldata.sort_by_key(|cell| (cell.r, cell.c));
    Ok(ParsedWorksheet {
        sheet,
        row: max_row,
        column: max_column,
        missing_results,
    })
}

fn truthy(value: Option<&String>) -> bool {
    value.is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
}

fn finish_cell(
    raw: RawCell,
    shared_strings: &[SharedString],
    styles: &StyleTable,
    themes: &[Option<String>],
    cells: &mut BTreeMap<(usize, usize), CellData>,
    max_row: &mut usize,
    max_column: &mut usize,
) -> Result<(), ExcelPreviewError> {
    let Some((r, c)) = parse_cell_reference(&raw.reference) else {
        return Ok(());
    };
    *max_row = (*max_row).max(r + 1);
    *max_column = (*max_column).max(c + 1);
    let xf = styles.xfs.get(raw.style).or_else(|| styles.xfs.first());
    let format_code = xf
        .and_then(|xf| {
            builtin_format(xf.num_fmt_id)
                .map(str::to_owned)
                .or_else(|| styles.num_fmts.get(&xf.num_fmt_id).cloned())
        })
        .unwrap_or_else(|| "General".into());
    let mut cell = Cell::default();
    if !raw.formula.is_empty() {
        cell.f = Some(format!("={}", raw.formula));
    }
    match raw.kind.as_str() {
        "s" => {
            let index = raw
                .value
                .parse::<usize>()
                .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
            let shared = shared_strings
                .get(index)
                .ok_or_else(|| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
            cell.v = Some(Value::String(shared.text.clone()));
            if shared.runs.len() > 1
                || shared
                    .runs
                    .iter()
                    .any(|run| run.bl.is_some() || run.it.is_some() || run.fc.is_some())
            {
                cell.ct = Some(CellContentType {
                    fa: format_code.clone(),
                    t: "inlineStr".into(),
                    s: Some(shared.runs.clone()),
                });
            }
        }
        "inlineStr" => cell.v = Some(Value::String(raw.inline.clone())),
        "str" | "e" => {
            if raw.has_value {
                cell.v = Some(Value::String(raw.value.clone()));
            }
        }
        "b" => {
            if raw.has_value {
                cell.v = Some(Value::Bool(
                    raw.value == "1" || raw.value.eq_ignore_ascii_case("true"),
                ));
            }
        }
        _ => {
            if raw.has_value && !raw.value.is_empty() {
                let value = raw
                    .value
                    .parse::<f64>()
                    .map_err(|_| ExcelPreviewError::new(ExcelFailureCode::Invalid))?;
                cell.v = Some(number(value));
            }
        }
    }
    if let Some(xf) = xf {
        apply_style(&mut cell, xf, styles, themes);
    }
    let mut cell = format_cell(cell, &format_code);
    if cell.f.is_some() && !raw.has_value {
        cell.m = Some(String::new());
    }
    cells.insert((r, c), CellData { r, c, v: cell });
    Ok(())
}

fn builtin_format(id: usize) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        14 => "yyyy-mm-dd",
        22 => "m/d/yy h:mm",
        49 => "@",
        _ => return None,
    })
}

fn apply_style(cell: &mut Cell, xf: &XfStyle, styles: &StyleTable, themes: &[Option<String>]) {
    if let Some(font) = styles.fonts.get(xf.font_id) {
        cell.bl = Some(u8::from(font.bold));
        cell.it = Some(u8::from(font.italic));
        cell.cl = Some(u8::from(font.strike));
        cell.un = Some(u8::from(font.underline));
        cell.ff = font.name.clone();
        cell.fs = font.size;
        cell.fc = color_of(font.color.as_ref(), themes);
    }
    if let Some(fill) = styles.fills.get(xf.fill_id) {
        if fill.solid {
            cell.bg = color_of(fill.color.as_ref(), themes);
        }
    }
    let alignment = &xf.alignment;
    if let Some(horizontal) = &alignment.horizontal {
        cell.ht = Some(match horizontal.as_str() {
            "center" => 0,
            "right" => 2,
            _ => 1,
        });
    }
    cell.vt = Some(match alignment.vertical.as_deref() {
        Some("top") => 1,
        Some("middle") => 0,
        _ => 2,
    });
    cell.tb = Some(if alignment.wrap_text {
        "2".into()
    } else {
        "1".into()
    });
    if alignment.vertical_text {
        cell.tr = Some("3".into());
    } else if let Some(rotation) = alignment.text_rotation {
        cell.rt = Some(rotation);
    }
}

fn parse_cell_reference(reference: &str) -> Option<(usize, usize)> {
    let split = reference.find(|character: char| character.is_ascii_digit())?;
    let letters = &reference[..split];
    let digits = &reference[split..];
    if letters.is_empty() || digits.is_empty() {
        return None;
    }
    let mut column = 0usize;
    for character in letters.chars() {
        let value = character.to_ascii_uppercase() as usize;
        if !(65..=90).contains(&value) {
            return None;
        }
        column = column.checked_mul(26)?.checked_add(value - 64)?;
    }
    let row = digits.parse::<usize>().ok()?;
    Some((row.saturating_sub(1), column.saturating_sub(1)))
}

fn parse_range(reference: &str) -> Option<((usize, usize), (usize, usize))> {
    let (start, end) = reference.split_once(':').unwrap_or((reference, reference));
    Some((parse_cell_reference(start)?, parse_cell_reference(end)?))
}

fn within_bounds<T>(values: &mut BTreeMap<usize, T>, length: usize) {
    values.retain(|index, _| *index < length);
}

pub fn column_pixels(width: f64) -> f64 {
    (if width < 1.0 {
        width * 12.0
    } else {
        width * 7.0 + 5.0
    })
    .floor()
}

pub fn border_edge(style: Option<&str>, color: Option<String>) -> Option<BorderEdge> {
    let style = BORDER_STYLES
        .iter()
        .find(|(name, _)| Some(*name) == style)
        .map(|(_, value)| *value)?;
    Some(BorderEdge {
        style,
        color: color.unwrap_or_else(|| "#000000".into()),
    })
}

pub fn border_info(
    row: usize,
    column: usize,
    border: &BorderStyleSet,
    themes: &[Option<String>],
) -> Option<BorderInfo> {
    let value = BorderValue {
        row_index: row,
        col_index: column,
        t: border_edge(
            border.top.style.as_deref(),
            color_of(border.top.color.as_ref(), themes),
        ),
        b: border_edge(
            border.bottom.style.as_deref(),
            color_of(border.bottom.color.as_ref(), themes),
        ),
        l: border_edge(
            border.left.style.as_deref(),
            color_of(border.left.color.as_ref(), themes),
        ),
        r: border_edge(
            border.right.style.as_deref(),
            color_of(border.right.color.as_ref(), themes),
        ),
    };
    (value.t.is_some() || value.b.is_some() || value.l.is_some() || value.r.is_some()).then(|| {
        BorderInfo {
            range_type: "cell".into(),
            value,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a1_references_and_ranges() {
        assert_eq!(parse_cell_reference("B12"), Some((11, 1)));
        assert_eq!(parse_range("A1:C3"), Some(((0, 0), (2, 2))));
    }

    #[test]
    fn converts_excel_width_to_pixels() {
        assert_eq!(column_pixels(20.0), 145.0);
        assert_eq!(column_pixels(0.5), 6.0);
    }
}
