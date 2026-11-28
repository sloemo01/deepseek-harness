//! ANSI output parsing for the terminal panel: a faithful Rust port of
//! `ui-primitives/src/ansi.ts` (`parseAnsiLines`), which has no owning Rust
//! lane yet. The pipeline matches the oracle: strip OSC and non-CSI escapes,
//! replay cursor movements into a column buffer, then fold SGR state into
//! styled runs resolved against the same theme-token mapping.

use dsh_ui_prelude::gpui::Rgba;

/// Terminal tab stop width; a tab advances to the next multiple of this.
const TAB_WIDTH: usize = 8;

/// The 8/16 basic ANSI colors as anser reports them (`r,g,b` triples).
const BASIC_RGB: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (187, 0, 0),
    (0, 187, 0),
    (187, 187, 0),
    (0, 0, 187),
    (187, 0, 187),
    (0, 187, 187),
    (187, 187, 187),
    (85, 85, 85),
    (255, 85, 85),
    (85, 255, 85),
    (255, 255, 85),
    (85, 85, 255),
    (255, 85, 255),
    (85, 255, 255),
    (255, 255, 255),
];

/// Theme token a basic ANSI color maps onto (`TOKEN_BY_BASIC_RGB`); magenta
/// and all 256/truecolor values stay literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenColor {
    LabelPrimary,
    LabelTertiary,
    ErrorPrimary,
    ErrorSecondary,
    SuccessPrimary,
    SuccessSecondary,
    WarnPrimary,
    WarnSecondary,
    BusinessPrimary,
    StaticBlue400,
    StaticBlue500,
    StaticBlue600,
}

fn token_by_basic_rgb(rgb: (u8, u8, u8)) -> Option<TokenColor> {
    Some(match rgb {
        (0, 0, 0) | (255, 255, 255) => TokenColor::LabelPrimary,
        (85, 85, 85) => TokenColor::LabelTertiary,
        (187, 0, 0) => TokenColor::ErrorPrimary,
        (255, 85, 85) => TokenColor::ErrorSecondary,
        (0, 187, 0) => TokenColor::SuccessPrimary,
        (0, 255, 0) => TokenColor::SuccessSecondary,
        (187, 187, 0) => TokenColor::WarnPrimary,
        (255, 255, 85) => TokenColor::WarnSecondary,
        (0, 0, 187) => TokenColor::BusinessPrimary,
        (85, 85, 255) => TokenColor::StaticBlue400,
        (0, 187, 187) => TokenColor::StaticBlue600,
        (85, 255, 255) => TokenColor::StaticBlue500,
        _ => return None,
    })
}

/// One color as a run carries it: a theme token (the foreground-only case) or
/// a literal rgb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnsiColor {
    Token(TokenColor),
    Literal(Rgba),
}

fn rgb((r, g, b): (u8, u8, u8)) -> Rgba {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

/// xterm 256-palette entry `n` (anser emits the same cube and grayscale).
fn palette_256(n: u8) -> (u8, u8, u8) {
    if n < 16 {
        return BASIC_RGB[n as usize];
    }
    if n >= 232 {
        let level = 8 + (n - 232) * 10;
        return (level, level, level);
    }
    let cube = n - 16;
    let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
    (level(cube / 36), level((cube / 6) % 6), level(cube % 6))
}

/// A cell's graphic state, normalized: the current state, not a transcript.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SgrState {
    fg: String,
    bg: String,
    /// Attribute parameters in force (`1` bold, `4` underline, …).
    attrs: Vec<String>,
}

/// Attribute closers, mapped to the opener parameters each one turns off.
fn attr_closers(code: &str) -> &'static [&'static str] {
    match code {
        "22" => &["1", "2"],
        "23" => &["3"],
        "24" => &["4"],
        "25" => &["5", "6"],
        "27" => &["7"],
        "28" => &["8"],
        "29" => &["9"],
        _ => &[],
    }
}

/// `foldSgr`: fold one SGR sequence's parameters into the state it produces.
fn fold_sgr(state: &SgrState, params: &str) -> SgrState {
    let codes: Vec<&str> = if params.is_empty() {
        vec!["0"]
    } else {
        params.split(';').collect()
    };
    let mut next = state.clone();
    let mut index = 0;
    while index < codes.len() {
        let code = codes[index];
        if code.is_empty() || code == "0" {
            next = SgrState::default();
            index += 1;
            continue;
        }
        if code == "38" || code == "48" {
            let kind = codes.get(index + 1).copied().unwrap_or("");
            let span = if kind == "2" {
                4
            } else if kind == "5" {
                2
            } else {
                0
            };
            let end = (index + span + 1).min(codes.len());
            let value = codes[index..end].join(";");
            if code == "38" {
                next.fg = value;
            } else {
                next.bg = value;
            }
            index += span + 1;
            continue;
        }
        let closes = attr_closers(code);
        if !closes.is_empty() {
            next.attrs.retain(|attr| !closes.contains(&attr.as_str()));
            index += 1;
            continue;
        }
        if code == "39" {
            next.fg.clear();
            index += 1;
            continue;
        }
        if code == "49" {
            next.bg.clear();
            index += 1;
            continue;
        }
        if let Ok(numeric) = code.parse::<u32>() {
            if (30..=37).contains(&numeric) || (90..=97).contains(&numeric) {
                next.fg = code.to_string();
                index += 1;
                continue;
            }
            if (40..=47).contains(&numeric) || (100..=107).contains(&numeric) {
                next.bg = code.to_string();
                index += 1;
                continue;
            }
        }
        if !next.attrs.iter().any(|a| a == code) {
            next.attrs.push(code.to_string());
        }
        index += 1;
    }
    next
}

/// `openSgr`: the one canonical sequence establishing a state from default.
fn open_sgr(state: &SgrState) -> String {
    let mut codes = state.attrs.clone();
    if !state.fg.is_empty() {
        codes.push(state.fg.clone());
    }
    if !state.bg.is_empty() {
        codes.push(state.bg.clone());
    }
    if codes.is_empty() {
        String::new()
    } else {
        format!("\u{1b}[{}m", codes.join(";"))
    }
}

/// Whether a character occupies two terminal columns (`WIDE_CHAR`): CJK
/// scripts, fullwidth forms, CJK punctuation, and emoji presentation.
fn is_wide(ch: char) -> bool {
    let code = ch as u32;
    if code < 0x1100 {
        return false;
    }
    if ch.is_alphabetic() {
        // Han, Hiragana, Katakana, Hangul blocks.
        if (0x2e80..=0x9fff).contains(&code)
            || (0x3040..=0x30ff).contains(&code)
            || (0xac00..=0xd7af).contains(&code)
            || (0x1100..=0x11ff).contains(&code)
            || (0x20000..=0x2a6df).contains(&code)
        {
            return true;
        }
    }
    // Fullwidth forms and CJK punctuation.
    if (0xff01..=0xff60).contains(&code) || (0x3000..=0x303e).contains(&code) {
        return true;
    }
    // Emoji presentation blocks (the U+2600–U+27BF text-presentation symbols
    // stay single-width).
    (0x1f000..=0x1faff).contains(&code)
}

/// `ZERO_WIDTH`: combining marks and other zero-width code points.
fn is_zero_width(ch: char) -> bool {
    let code = ch as u32;
    (0x0300..=0x036f).contains(&code)
        || (0x200b..=0x200f).contains(&code)
        || code == 0x2060
        || code == 0xfeff
        || (0x20d0..=0x20ff).contains(&code)
}

/// One replayed column: the state it was written with, and its character.
#[derive(Clone, Debug)]
struct Cell {
    sgr: SgrState,
    ch: String,
    /// The trailing half of a wide character's two-column pair.
    spacer: bool,
}

/// One CSI sequence inside a line: byte range, raw parameters, final byte.
struct Csi {
    start: usize,
    end: usize,
    params: String,
    final_byte: char,
}

/// Split out CSI sequences the way anser's regex does:
/// `\x1b[<params><intermediates><final>`.
fn scan_csi(line: &str) -> Vec<Csi> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b'[') {
            let start = index;
            index += 2;
            let param_start = index;
            while index < bytes.len() && (0x30..=0x3f).contains(&bytes[index]) {
                index += 1;
            }
            let params = line[param_start..index].to_string();
            while index < bytes.len() && (0x20..=0x2f).contains(&bytes[index]) {
                index += 1;
            }
            if index < bytes.len() && (0x40..=0x7e).contains(&bytes[index]) {
                let final_byte = bytes[index] as char;
                index += 1;
                out.push(Csi {
                    start,
                    end: index,
                    params,
                    final_byte,
                });
            }
            // An unterminated sequence is dropped with the escape byte; the
            // remainder scans as plain text.
            continue;
        }
        index += 1;
    }
    out
}

/// `replayLine`: paint one line's cursor movements into a column buffer and
/// re-emit it as canonical runs.
fn replay_line(line: &str, entry_sgr: &SgrState) -> (String, SgrState) {
    let mut columns: Vec<Option<Cell>> = Vec::new();
    let mut cursor: usize = 0;
    let mut sgr = entry_sgr.clone();

    fn ensure(columns: &mut Vec<Option<Cell>>, index: usize) {
        if columns.len() <= index {
            columns.resize(index + 1, None);
        }
    }

    // Clear a cell and, for a wide pair, its partner: a terminal erases both.
    // `$columns` is a `&mut Vec<Option<Cell>>` expression, reborrowed per use.
    macro_rules! clear {
        ($columns:expr, $index:expr, $fill:expr, $sgr:expr) => {{
            let columns: &mut Vec<Option<Cell>> = &mut *$columns;
            let index = $index;
            ensure(columns, index);
            let partner_wide = match columns.get(index).and_then(|c| c.as_ref()) {
                Some(cell) if cell.spacer && index > 0 => Some(index - 1),
                Some(cell) if !cell.spacer && is_wide(cell.ch.chars().next().unwrap_or(' ')) => {
                    match columns.get(index + 1).and_then(|c| c.as_ref()) {
                        Some(next) if next.spacer => Some(index + 1),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(partner) = partner_wide {
                ensure(columns, partner);
                columns[partner] = Some(Cell {
                    sgr: $sgr.clone(),
                    ch: $fill.clone(),
                    spacer: false,
                });
            }
            columns[index] = Some(Cell {
                sgr: $sgr.clone(),
                ch: $fill,
                spacer: false,
            });
        }};
    }

    let consume =
        |columns: &mut Vec<Option<Cell>>, chunk: &str, cursor: &mut usize, sgr: &SgrState| {
            for ch in chunk.chars() {
                if ch == '\r' {
                    *cursor = 0;
                    continue;
                }
                if ch == '\u{8}' {
                    *cursor = cursor.saturating_sub(1);
                    continue;
                }
                if ch == '\t' {
                    let stop = *cursor + TAB_WIDTH - (*cursor % TAB_WIDTH);
                    while *cursor < stop {
                        ensure(columns, *cursor);
                        if columns[*cursor].is_none() {
                            columns[*cursor] = Some(Cell {
                                sgr: sgr.clone(),
                                ch: " ".into(),
                                spacer: false,
                            });
                        }
                        *cursor += 1;
                    }
                    continue;
                }
                if is_zero_width(ch) {
                    if *cursor > 0 {
                        if let Some(Some(base)) = columns.get_mut(*cursor - 1) {
                            base.ch.push(ch);
                        }
                    }
                    continue;
                }
                // Writing over either half of a wide pair blanks the other half.
                clear!(columns, *cursor, " ".to_string(), sgr);
                columns[*cursor] = Some(Cell {
                    sgr: sgr.clone(),
                    ch: ch.to_string(),
                    spacer: false,
                });
                *cursor += 1;
                if is_wide(ch) {
                    ensure(columns, *cursor);
                    columns[*cursor] = Some(Cell {
                        sgr: sgr.clone(),
                        ch: String::new(),
                        spacer: true,
                    });
                    *cursor += 1;
                }
            }
        };

    let mut at = 0;
    for csi in scan_csi(line) {
        consume(&mut columns, &line[at..csi.start], &mut cursor, &sgr);
        at = csi.end;
        if csi.final_byte == 'K' {
            let mode = csi.params.split(';').next().unwrap_or("").to_string();
            if mode == "1" {
                for index in 0..=cursor {
                    clear!(&mut columns, index, " ".to_string(), sgr);
                }
            } else if mode == "2" {
                columns.clear();
            } else {
                columns.truncate(cursor);
            }
            continue;
        }
        if csi.final_byte != 'm' {
            continue;
        }
        sgr = fold_sgr(&sgr, &csi.params);
    }
    consume(&mut columns, &line[at..], &mut cursor, &sgr);

    // Re-emit the columns, opening a run only where its state changes.
    let mut out = String::new();
    let mut active = entry_sgr.clone();
    let none = SgrState::default();
    for index in 0..columns.len() {
        let column = columns[index].clone().unwrap_or(Cell {
            sgr: none.clone(),
            ch: " ".into(),
            spacer: false,
        });
        if column.sgr != active {
            if active != none {
                out.push_str("\u{1b}[0m");
            }
            out.push_str(&open_sgr(&column.sgr));
            active = column.sgr.clone();
        }
        let lead_intact = index > 0
            && columns
                .get(index - 1)
                .and_then(|c| c.as_ref())
                .is_some_and(|c| !c.spacer && is_wide(c.ch.chars().next().unwrap_or(' ')));
        if column.spacer && !lead_intact {
            out.push(' ');
        } else {
            out.push_str(&column.ch);
        }
    }
    if active != sgr {
        if active != none {
            out.push_str("\u{1b}[0m");
        }
        out.push_str(&open_sgr(&sgr));
    }
    (out, sgr)
}

/// `\r`/`\x08`/erase-in-line force a column replay.
fn needs_replay(line: &str) -> bool {
    line.contains('\r')
        || line.contains('\u{8}')
        || scan_csi(line).iter().any(|c| c.final_byte == 'K')
}

/// `applyCursorMovements`: replay every line; SGR state threads across lines.
fn apply_cursor_movements(text: &str) -> String {
    let mut replayed: Vec<String> = Vec::new();
    let mut sgr = SgrState::default();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if needs_replay(line) {
            let (text, end) = replay_line(line, &sgr);
            replayed.push(text);
            sgr = end;
            continue;
        }
        replayed.push(line.to_string());
        for csi in scan_csi(line) {
            if csi.final_byte == 'm' {
                sgr = fold_sgr(&sgr, &csi.params);
            }
        }
    }
    replayed.join("\n")
}

/// `sanitize`: remove OSC strings, non-CSI escapes and inert C0 controls.
fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            match chars.peek() {
                Some(']') => {
                    // OSC: consume until BEL, an ESC\ terminator, or end; a
                    // lone ESC ends the string the way the oracle regex does.
                    chars.next();
                    while let Some(&c) = chars.peek() {
                        if c == '\u{7}' {
                            chars.next();
                            break;
                        }
                        if c == '\u{1b}' {
                            chars.next();
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                        chars.next();
                    }
                }
                Some('[') => {
                    // CSI survives for the SGR/replay pass.
                    out.push(ch);
                }
                Some(_) => {
                    // Non-CSI escape: intermediates then one final byte.
                    while matches!(chars.peek(), Some(c) if ('\u{20}'..='\u{2f}').contains(c)) {
                        chars.next();
                    }
                    if matches!(chars.peek(), Some(c) if ('\u{30}'..='\u{7e}').contains(c)) {
                        chars.next();
                    }
                }
                None => {}
            }
            continue;
        }
        out.push(ch);
    }
    // Inert C0 controls drop AFTER the replay, matching the oracle's ordering:
    // carriage return and backspace steer the column buffer first, and only
    // then lose their byte. Tab, newline and ESC survive the whole pipeline.
    let replayed = apply_cursor_movements(&out);
    replayed
        .chars()
        .filter(|ch| {
            let code = *ch as u32;
            !((0x00..=0x07).contains(&code)
                || (0x0b..=0x1a).contains(&code)
                || (0x1c..=0x1f).contains(&code)
                || code == 0x7f)
        })
        .collect()
}

/// Resolved inline style of one run (`resolveStyle`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnsiStyle {
    pub color: Option<AnsiColor>,
    pub background: Option<Rgba>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub hidden: bool,
}

/// One run of terminal text; `style` is `None` for text with no SGR state.
#[derive(Clone, Debug, PartialEq)]
pub struct AnsiSpan {
    pub text: String,
    pub style: Option<AnsiStyle>,
}

/// The spans of one output line, in order.
pub type AnsiLine = Vec<AnsiSpan>;

/// Resolve one SGR color expression (`31`, `38;5;208`, `48;2;1;2;3`) to rgb.
fn resolve_rgb(expr: &str) -> Option<(u8, u8, u8)> {
    let codes: Vec<&str> = expr.split(';').collect();
    let first = codes.first()?.parse::<u32>().ok()?;
    if (30..=37).contains(&first) {
        return Some(BASIC_RGB[(first - 30) as usize]);
    }
    if (90..=97).contains(&first) {
        return Some(BASIC_RGB[(first - 90 + 8) as usize]);
    }
    if (40..=47).contains(&first) {
        return Some(BASIC_RGB[(first - 40) as usize]);
    }
    if (100..=107).contains(&first) {
        return Some(BASIC_RGB[(first - 100 + 8) as usize]);
    }
    if first == 38 || first == 48 {
        match codes.get(1).copied() {
            Some("5") => {
                let n = codes.get(2)?.parse::<u8>().ok()?;
                return Some(palette_256(n));
            }
            Some("2") => {
                let r = codes.get(2)?.parse::<u8>().ok()?;
                let g = codes.get(3)?.parse::<u8>().ok()?;
                let b = codes.get(4)?.parse::<u8>().ok()?;
                return Some((r, g, b));
            }
            _ => return None,
        }
    }
    None
}

/// `resolveStyle`: token-map foreground-only runs; a run painting its own
/// background keeps the literal pair.
fn resolve_style(state: &SgrState) -> Option<AnsiStyle> {
    if state.fg.is_empty() && state.bg.is_empty() && state.attrs.is_empty() {
        return None;
    }
    let mut style = AnsiStyle {
        background: if state.bg.is_empty() {
            None
        } else {
            resolve_rgb(&state.bg).map(rgb)
        },
        ..AnsiStyle::default()
    };
    if !state.fg.is_empty() {
        if let Some(fg) = resolve_rgb(&state.fg) {
            style.color = Some(if style.background.is_none() {
                token_by_basic_rgb(fg).map_or(AnsiColor::Literal(rgb(fg)), AnsiColor::Token)
            } else {
                AnsiColor::Literal(rgb(fg))
            });
        }
    }
    for attr in &state.attrs {
        match attr.as_str() {
            "1" => style.bold = true,
            "2" => style.dim = true,
            "3" => style.italic = true,
            "4" => style.underline = true,
            // `blink` is deliberately not reproduced.
            "9" => style.strikethrough = true,
            "8" => style.hidden = true,
            _ => {}
        }
    }
    Some(style)
}

/// `parseAnsiLines`: parse command output into styled spans grouped by line.
/// Always returns at least one line, possibly empty.
pub fn parse_ansi_lines(text: &str) -> Vec<AnsiLine> {
    let sanitized = sanitize(text);
    let mut lines: Vec<AnsiLine> = vec![Vec::new()];
    let mut state = SgrState::default();
    let mut at = 0;
    let push_run = |lines: &mut Vec<AnsiLine>, run: &str, style: &Option<AnsiStyle>| {
        for (index, part) in run.split('\n').enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines
                    .last_mut()
                    .expect("one line always exists")
                    .push(AnsiSpan {
                        text: part.to_string(),
                        style: style.clone(),
                    });
            }
        }
    };
    for csi in scan_csi(&sanitized) {
        if csi.final_byte != 'm' {
            continue;
        }
        let run = &sanitized[at..csi.start];
        let style = resolve_style(&state);
        push_run(&mut lines, run, &style);
        state = fold_sgr(&state, &csi.params);
        at = csi.end;
    }
    let style = resolve_style(&state);
    push_run(&mut lines, &sanitized[at..], &style);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[AnsiLine]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.iter().map(|s| s.text.as_str()).collect::<String>())
            .collect()
    }

    #[test]
    fn plain_text_parses_to_lines() {
        let lines = parse_ansi_lines("hello\nworld\n");
        assert_eq!(plain(&lines), ["hello", "world", ""]);
        assert!(lines[0].iter().all(|s| s.style.is_none()));
    }

    #[test]
    fn sgr_color_runs_resolve_tokens() {
        let lines = parse_ansi_lines("\u{1b}[31merror\u{1b}[0m plain");
        let spans = &lines[0];
        assert_eq!(spans[0].text, "error");
        assert_eq!(
            spans[0].style.as_ref().and_then(|s| s.color),
            Some(AnsiColor::Token(TokenColor::ErrorPrimary))
        );
        assert_eq!(spans[1].text, " plain");
        assert!(spans[1].style.is_none());
    }

    #[test]
    fn carriage_return_replays_columns() {
        // `100%\rOK` shows `OK0%`: the shorter redraw leaves the tail standing.
        let lines = parse_ansi_lines("100%\rOK");
        assert_eq!(plain(&lines), ["OK0%"]);
    }

    #[test]
    fn erase_in_line_drops_the_frame_tail() {
        let lines = parse_ansi_lines("abcdef\r\u{1b}[Kxy");
        assert_eq!(plain(&lines), ["xy"]);
    }

    #[test]
    fn backspace_keeps_unwritten_cells() {
        let lines = parse_ansi_lines("abc\u{8}");
        assert_eq!(plain(&lines), ["abc"]);
    }

    #[test]
    fn osc_and_control_bytes_are_stripped() {
        let lines = parse_ansi_lines("\u{1b}]0;title\u{7}text\u{0}\u{1b}[31mx");
        let joined: String = lines[0].iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "textx");
    }

    #[test]
    fn bold_and_close_attributes() {
        let lines = parse_ansi_lines("\u{1b}[1mbold\u{1b}[22mnormal");
        assert!(lines[0][0].style.as_ref().is_some_and(|s| s.bold));
        assert!(lines[0][1].style.is_none());
    }

    #[test]
    fn crlf_endings_are_not_replayed() {
        let lines = parse_ansi_lines("one\r\ntwo\r\n");
        assert_eq!(plain(&lines), ["one", "two", ""]);
    }

    #[test]
    fn wide_characters_hold_two_columns() {
        // Redrawing one column over a wide lead blanks its spacer.
        let lines = parse_ansi_lines("ab汉cd\r\u{1b}[2Kxy");
        assert_eq!(plain(&lines), ["xy"]);
    }
}
