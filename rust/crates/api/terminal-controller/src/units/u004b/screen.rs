//! Plain-text projection of the terminal emulator buffer plus the native terminal emulation needed by this crate.
//!
//! `xterm/headless` is the TypeScript oracle. This module implements the externally relevant part of that
//! contract natively: carriage-return rewrites, wrapping and wide-cell occupancy, scrollback trimming, cursor
//! movement, erasure, insertion/deletion, scroll regions and alternate-screen switching.

use super::types::{TerminalScreenMarkLines, TerminalScreenPage, TerminalScreenRequest};

/// Whether a buffer is the normal scrollback buffer or the alternate application buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalBufferKind {
    Normal,
    Alternate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cell {
    text: String,
    width: usize,
    continuation: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            text: String::new(),
            width: 1,
            continuation: false,
        }
    }
}

/// One rendered terminal row. `wrapped` means this row continues the preceding logical line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalBufferRow {
    cells: Vec<Cell>,
    pub wrapped: bool,
}

impl TerminalBufferRow {
    fn blank(cols: usize) -> Self {
        Self {
            cells: vec![Cell::default(); cols],
            wrapped: false,
        }
    }

    fn resize(&mut self, cols: usize) {
        self.cells.resize(cols, Cell::default());
    }

    /// Render this row without trimming cell padding.
    pub fn translate_to_string(&self) -> String {
        let mut output = String::new();
        for cell in &self.cells {
            if cell.continuation {
                continue;
            }
            if cell.text.is_empty() {
                output.push(' ');
            } else {
                output.push_str(&cell.text);
            }
        }
        output
    }

    fn blank_text(&self) -> bool {
        self.cells
            .iter()
            .all(|cell| cell.continuation || cell.text.is_empty())
    }

    fn clear(&mut self) {
        for cell in &mut self.cells {
            *cell = Cell::default();
        }
        self.wrapped = false;
    }

    fn clear_range(&mut self, from: usize, to: usize) {
        let end = to.min(self.cells.len());
        for index in from.min(end)..end {
            self.cells[index] = Cell::default();
        }
    }
}

/// Dense terminal buffer row access used by the plain-text projection functions.
pub struct TerminalBuffer<'a> {
    emulator: &'a TerminalEmulator,
    rows: &'a [TerminalBufferRow],
    /// Absolute index of row zero in this dense buffer after scrollback trimming.
    origin: usize,
    /// Number of viewport rows above the cursor viewport represented by `base_y`.
    base_y: usize,
    cursor_y: usize,
    kind: TerminalBufferKind,
}

impl TerminalBuffer<'_> {
    pub fn kind(&self) -> TerminalBufferKind {
        self.kind
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn base_y(&self) -> usize {
        self.base_y
    }

    pub fn cursor_y(&self) -> usize {
        self.cursor_y
    }

    pub fn row(&self, row: usize) -> Option<&TerminalBufferRow> {
        self.rows.get(row)
    }

    fn absolute_cursor(&self) -> usize {
        self.base_y + self.cursor_y
    }

    /// Private emulator access is held only to keep the buffer's lifetime tied to its terminal.
    #[allow(dead_code)]
    fn owner(&self) -> &TerminalEmulator {
        self.emulator
    }
}

/// Last buffer row that carries content: the cursor row or a later non-blank row.
pub fn last_content_row(buffer: &TerminalBuffer<'_>) -> isize {
    if buffer.len() == 0 {
        return -1;
    }
    let mut row = buffer.len() as isize - 1;
    let cursor = buffer.absolute_cursor() as isize;
    while row > cursor {
        let Some(line) = buffer.row(row as usize) else {
            break;
        };
        if !line.blank_text() {
            break;
        }
        row -= 1;
    }
    row
}

/// First row of the logical line that holds the cursor.
pub fn cursor_line_start(buffer: &TerminalBuffer<'_>) -> usize {
    let mut row = buffer.absolute_cursor();
    while row > 0 && buffer.row(row).is_some_and(|line| line.wrapped) {
        row -= 1;
    }
    row
}

/// Join wrapped rows into logical lines and trim each line's trailing cell padding.
pub fn render_lines(buffer: &TerminalBuffer<'_>, from: usize, to: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current: Option<String> = None;
    let end = to.min(buffer.len());
    for row in from.min(end)..end {
        let Some(line) = buffer.row(row) else {
            continue;
        };
        if current.is_some() && line.wrapped {
            current
                .as_mut()
                .expect("current checked")
                .push_str(&line.translate_to_string());
            continue;
        }
        if let Some(done) = current.replace(line.translate_to_string()) {
            lines.push(trim_terminal_padding(&done));
        }
    }
    if let Some(done) = current {
        lines.push(trim_terminal_padding(&done));
    }
    lines
}

fn trim_terminal_padding(text: &str) -> String {
    text.trim_end().to_owned()
}

/// Select a newest-relative page and keep its newest bytes within the byte bound.
pub fn page_lines(lines: &[String], request: TerminalScreenRequest) -> TerminalScreenPage {
    let end = lines.len().saturating_sub(request.offset);
    let begin = end.saturating_sub(request.count);
    let selected = &lines[begin.min(lines.len())..end.min(lines.len())];
    let mut bytes = 0usize;
    let mut first = selected.len();
    while first > 0 {
        let next = selected[first - 1].len() + usize::from(first != selected.len());
        if bytes + next > request.max_bytes {
            break;
        }
        bytes += next;
        first -= 1;
    }
    let mut kept = selected[first..].to_vec();
    let mut truncated = first > 0;
    if kept.is_empty() && !selected.is_empty() {
        kept.push(tail_within(
            &selected[selected.len() - 1],
            request.max_bytes,
        ));
        truncated = true;
    }
    TerminalScreenPage {
        text: kept.join("\n"),
        total_lines: lines.len(),
        line_begin: request.offset,
        line_end: request.offset + kept.len(),
        truncated,
    }
}

/// Keep the newest complete grapheme-like clusters that fit in `max_bytes`.
///
/// Rust std does not expose UAX #29 tables, so this implements the terminal-relevant cluster rules: combining
/// marks, variation selectors, emoji modifiers, keycap combining marks and ZWJ sequences remain attached to
/// their base. Regional indicators are paired. It deliberately never splits a UTF-8 scalar sequence.
pub fn tail_within(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let clusters = grapheme_clusters(text);
    let mut bytes = 0usize;
    let mut first = clusters.len();
    while first > 0 {
        let size = clusters[first - 1].len();
        if bytes + size > max_bytes {
            break;
        }
        bytes += size;
        first -= 1;
    }
    clusters[first..].concat()
}

fn grapheme_clusters(text: &str) -> Vec<String> {
    let mut clusters: Vec<String> = Vec::new();
    let mut regional_run = 0usize;
    for character in text.chars() {
        let regional = is_regional_indicator(character);
        let attach = matches!(character, '\u{200d}')
            || is_combining_mark(character)
            || is_variation_selector(character)
            || is_emoji_modifier(character)
            || clusters
                .last()
                .is_some_and(|cluster| cluster.ends_with('\u{200d}'));
        if clusters.is_empty() || (!attach && !(regional && regional_run % 2 == 1)) {
            clusters.push(character.to_string());
            regional_run = usize::from(regional);
        } else {
            clusters.last_mut().expect("nonempty").push(character);
            regional_run = if regional { regional_run + 1 } else { 0 };
        }
    }
    clusters
}

fn is_regional_indicator(character: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&character)
}

fn is_variation_selector(character: char) -> bool {
    ('\u{fe00}'..='\u{fe0f}').contains(&character)
        || ('\u{e0100}'..='\u{e01ef}').contains(&character)
}

fn is_emoji_modifier(character: char) -> bool {
    ('\u{1f3fb}'..='\u{1f3ff}').contains(&character)
}

fn is_combining_mark(character: char) -> bool {
    ('\u{0300}'..='\u{036f}').contains(&character)
        || ('\u{1ab0}'..='\u{1aff}').contains(&character)
        || ('\u{1dc0}'..='\u{1dff}').contains(&character)
        || ('\u{20d0}'..='\u{20ff}').contains(&character)
        || ('\u{fe20}'..='\u{fe2f}').contains(&character)
}

#[derive(Clone, Debug)]
struct BufferState {
    rows: Vec<TerminalBufferRow>,
    origin: usize,
    cursor_x: usize,
    cursor_y: usize,
    scroll_top: usize,
    scroll_bottom: usize,
}

impl BufferState {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            rows: (0..rows).map(|_| TerminalBufferRow::blank(cols)).collect(),
            origin: 0,
            cursor_x: 0,
            cursor_y: 0,
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
        }
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        for row in &mut self.rows {
            row.resize(cols);
        }
        let viewport = self.rows.len().saturating_sub(rows);
        let row_count = self.rows.len();
        self.rows.rotate_left(viewport.min(row_count));
        while self.rows.len() < rows {
            self.rows.push(TerminalBufferRow::blank(cols));
        }
        if self.rows.len() > rows {
            let remove = self.rows.len() - rows;
            self.rows.drain(..remove);
            self.origin += remove;
        }
        self.cursor_x = self.cursor_x.min(cols.saturating_sub(1));
        self.cursor_y = self.cursor_y.min(rows.saturating_sub(1));
        self.scroll_top = 0;
        self.scroll_bottom = rows.saturating_sub(1);
    }
}

/// A native bounded terminal emulator with an xterm-compatible plain-text projection.
#[derive(Clone, Debug)]
pub struct TerminalEmulator {
    cols: usize,
    rows: usize,
    scrollback: usize,
    normal: BufferState,
    alternate: BufferState,
    active: TerminalBufferKind,
    parser: ParserState,
    saved_cursor: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ParserState {
    Ground,
    Escape,
    Csi {
        params: String,
        private: bool,
        intermediate: String,
    },
    Osc {
        terminated_by_escape: bool,
    },
}

impl TerminalEmulator {
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
        Self {
            cols,
            rows,
            scrollback,
            normal: BufferState::new(cols, rows),
            alternate: BufferState::new(cols, rows),
            active: TerminalBufferKind::Normal,
            parser: ParserState::Ground,
            saved_cursor: None,
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.cols = cols;
        self.rows = rows;
        self.normal.resize(cols, rows);
        self.alternate.resize(cols, rows);
    }

    pub fn active_kind(&self) -> TerminalBufferKind {
        self.active
    }

    pub fn buffer(&self) -> TerminalBuffer<'_> {
        let state = self.state();
        let base_y = state.rows.len().saturating_sub(self.rows);
        TerminalBuffer {
            emulator: self,
            rows: &state.rows,
            origin: state.origin,
            base_y,
            cursor_y: state.cursor_y,
            kind: self.active,
        }
    }

    /// Write decoded terminal output. The parser is incremental; incomplete sequences remain pending.
    pub fn write(&mut self, data: &str) {
        for character in data.chars() {
            self.feed(character);
        }
    }

    /// Serialize the active buffer in the plain form consumed by this crate's snapshot recovery.
    /// Control attributes are not currently present in the native cell representation, so the exact recovery
    /// payload is the screen text using terminal line separators.
    pub fn serialize(&self) -> String {
        let buffer = self.buffer();
        let end = last_content_row(&buffer);
        if end < 0 {
            return String::new();
        }
        render_lines(&buffer, 0, end as usize + 1).join("\r\n")
    }

    /// Render a page from the active buffer as applied so far.
    pub fn read_page(&self, request: TerminalScreenRequest) -> TerminalScreenPage {
        let buffer = self.buffer();
        let end = last_content_row(&buffer);
        let lines = if end < 0 {
            Vec::new()
        } else {
            render_lines(&buffer, 0, end as usize + 1)
        };
        page_lines(&lines, request)
    }

    /// Mark the start of the cursor's logical line.
    pub fn mark(&self) -> TerminalScreenMark {
        let buffer = self.buffer();
        let absolute = self.state().origin + cursor_line_start(&buffer);
        TerminalScreenMark {
            kind: self.active,
            absolute_row: absolute,
            disposed: false,
        }
    }

    pub fn mark_lines(&self, mark: &mut TerminalScreenMark) -> TerminalScreenMarkLines {
        let buffer = self.buffer();
        let last = last_content_row(&buffer);
        let end = if last < 0 { 0 } else { last as usize + 1 };
        if buffer.kind() != mark.kind {
            return TerminalScreenMarkLines {
                lines: render_lines(&buffer, 0, end),
                truncated: false,
            };
        }
        let state = self.state();
        if mark.absolute_row < state.origin {
            return TerminalScreenMarkLines {
                lines: render_lines(&buffer, 0, end),
                truncated: true,
            };
        }
        let from = mark.absolute_row - state.origin;
        TerminalScreenMarkLines {
            lines: render_lines(&buffer, from, end),
            truncated: false,
        }
    }

    fn state(&self) -> &BufferState {
        match self.active {
            TerminalBufferKind::Normal => &self.normal,
            TerminalBufferKind::Alternate => &self.alternate,
        }
    }

    fn state_mut(&mut self) -> &mut BufferState {
        match self.active {
            TerminalBufferKind::Normal => &mut self.normal,
            TerminalBufferKind::Alternate => &mut self.alternate,
        }
    }

    fn feed(&mut self, character: char) {
        let state = std::mem::replace(&mut self.parser, ParserState::Ground);
        match (state, character) {
            (ParserState::Ground, '\u{1b}') => self.parser = ParserState::Escape,
            (ParserState::Ground, '\n' | '\u{0b}' | '\u{0c}') => {
                self.linefeed();
                self.parser = ParserState::Ground;
            }
            (ParserState::Ground, '\r') => {
                self.state_mut().cursor_x = 0;
                self.parser = ParserState::Ground;
            }
            (ParserState::Ground, '\x08') => {
                let state = self.state_mut();
                state.cursor_x = state.cursor_x.saturating_sub(1);
                self.parser = ParserState::Ground;
            }
            (ParserState::Ground, '\t') => {
                let cols = self.cols;
                let state = self.state_mut();
                state.cursor_x = ((state.cursor_x / 8) + 1)
                    .saturating_mul(8)
                    .min(cols.saturating_sub(1));
                self.parser = ParserState::Ground;
            }
            (ParserState::Ground, character) if character.is_control() => {
                self.parser = ParserState::Ground
            }
            (ParserState::Ground, character) => {
                self.print(character);
                self.parser = ParserState::Ground;
            }
            (ParserState::Escape, '[') => {
                self.parser = ParserState::Csi {
                    params: String::new(),
                    private: false,
                    intermediate: String::new(),
                }
            }
            (ParserState::Escape, ']') => {
                self.parser = ParserState::Osc {
                    terminated_by_escape: false,
                }
            }
            (ParserState::Escape, '7') => {
                let state = self.state();
                self.saved_cursor = Some((state.cursor_x, state.cursor_y));
                self.parser = ParserState::Ground;
            }
            (ParserState::Escape, '8') => {
                if let Some((x, y)) = self.saved_cursor {
                    let cols = self.cols;
                    let rows = self.rows;
                    let state = self.state_mut();
                    state.cursor_x = x.min(cols.saturating_sub(1));
                    state.cursor_y = y.min(rows.saturating_sub(1));
                }
                self.parser = ParserState::Ground;
            }
            (ParserState::Escape, 'D') => {
                self.linefeed();
                self.parser = ParserState::Ground;
            }
            (ParserState::Escape, 'E') => {
                self.linefeed();
                self.state_mut().cursor_x = 0;
                self.parser = ParserState::Ground;
            }
            (ParserState::Escape, 'M') => {
                self.reverse_index();
                self.parser = ParserState::Ground;
            }
            (ParserState::Escape, 'c') => {
                *self = TerminalEmulator::new(self.cols, self.rows, self.scrollback);
            }
            (ParserState::Escape, _) => self.parser = ParserState::Ground,
            (ParserState::Osc { .. }, '\x07') => self.parser = ParserState::Ground,
            (
                ParserState::Osc {
                    terminated_by_escape: true,
                },
                '\\',
            ) => self.parser = ParserState::Ground,
            (ParserState::Osc { .. }, '\u{1b}') => {
                self.parser = ParserState::Osc {
                    terminated_by_escape: true,
                }
            }
            (ParserState::Osc { .. }, _) => {
                self.parser = ParserState::Osc {
                    terminated_by_escape: false,
                }
            }
            (
                ParserState::Csi {
                    mut params,
                    mut private,
                    mut intermediate,
                },
                character,
            ) => {
                if params.is_empty() && intermediate.is_empty() && character == '?' {
                    private = true;
                    self.parser = ParserState::Csi {
                        params,
                        private,
                        intermediate,
                    };
                } else if character.is_ascii_digit() || character == ';' {
                    params.push(character);
                    self.parser = ParserState::Csi {
                        params,
                        private,
                        intermediate,
                    };
                } else if (' '..='/').contains(&character) {
                    intermediate.push(character);
                    self.parser = ParserState::Csi {
                        params,
                        private,
                        intermediate,
                    };
                } else {
                    self.apply_csi(&params, private, character);
                    self.parser = ParserState::Ground;
                }
            }
        }
    }

    fn print(&mut self, character: char) {
        let width = char_width(character);
        let cols = self.cols;
        let rows_count = self.rows;
        if width == 0 {
            let state = self.state_mut();
            let row = state.cursor_y + state.rows.len().saturating_sub(rows_count);
            if state.cursor_x > 0 {
                if let Some(cell) = state
                    .rows
                    .get_mut(row)
                    .and_then(|line| line.cells.get_mut(state.cursor_x - 1))
                {
                    cell.text.push(character);
                }
            }
            return;
        }
        if cols > 1 && self.state().cursor_x + width > cols {
            self.wrap_linefeed();
        }
        let state = self.state_mut();
        let viewport_start = state.rows.len().saturating_sub(rows_count);
        let row = viewport_start + state.cursor_y;
        if row >= state.rows.len() {
            state.rows.push(TerminalBufferRow::blank(cols));
        }
        let x = state.cursor_x.min(cols.saturating_sub(1));
        state.rows[row].cells[x] = Cell {
            text: character.to_string(),
            width,
            continuation: false,
        };
        if width == 2 && x + 1 < cols {
            state.rows[row].cells[x + 1] = Cell {
                text: String::new(),
                width: 0,
                continuation: true,
            };
        }
        state.cursor_x += width;
    }

    fn wrap_linefeed(&mut self) {
        self.linefeed();
        let viewport_start = self.state().rows.len().saturating_sub(self.rows);
        let row = viewport_start + self.state().cursor_y;
        if let Some(line) = self.state_mut().rows.get_mut(row) {
            line.wrapped = true;
        }
        self.state_mut().cursor_x = 0;
    }

    fn linefeed(&mut self) {
        let bottom = self.state().scroll_bottom;
        if self.state().cursor_y == bottom {
            self.scroll_up(1);
        } else {
            let rows = self.rows;
            let state = self.state_mut();
            state.cursor_y = (state.cursor_y + 1).min(rows.saturating_sub(1));
        }
    }

    fn reverse_index(&mut self) {
        if self.state().cursor_y == self.state().scroll_top {
            self.scroll_down(1);
        } else {
            let state = self.state_mut();
            state.cursor_y = state.cursor_y.saturating_sub(1);
        }
    }

    fn scroll_up(&mut self, count: usize) {
        for _ in 0..count {
            let full_normal_screen = self.active == TerminalBufferKind::Normal
                && self.state().scroll_top == 0
                && self.state().scroll_bottom + 1 == self.rows;
            if full_normal_screen {
                // In the normal buffer a full-screen scroll grows the dense row vector. The viewport is always
                // the last `rows` rows, so the row leaving the top naturally becomes scrollback.
                let cols = self.cols;
                let capacity = self.rows + self.scrollback;
                let state = self.state_mut();
                state.rows.push(TerminalBufferRow::blank(cols));
                let excess = state.rows.len().saturating_sub(capacity);
                if excess > 0 {
                    state.rows.drain(..excess);
                    state.origin += excess;
                }
                continue;
            }
            let cols = self.cols;
            let rows_count = self.rows;
            let state = self.state_mut();
            let viewport_start = state.rows.len().saturating_sub(rows_count);
            let top = viewport_start + state.scroll_top;
            let bottom = viewport_start + state.scroll_bottom;
            if top < state.rows.len() && bottom < state.rows.len() && top <= bottom {
                let removed = state.rows.remove(top);
                drop(removed);
                state.rows.insert(bottom, TerminalBufferRow::blank(cols));
            }
        }
    }

    fn scroll_down(&mut self, count: usize) {
        for _ in 0..count {
            let cols = self.cols;
            let rows_count = self.rows;
            let state = self.state_mut();
            let viewport_start = state.rows.len().saturating_sub(rows_count);
            let top = viewport_start + state.scroll_top;
            let bottom = viewport_start + state.scroll_bottom;
            if top < state.rows.len() && bottom < state.rows.len() && top <= bottom {
                state.rows.remove(bottom);
                state.rows.insert(top, TerminalBufferRow::blank(cols));
            }
        }
    }

    fn apply_csi(&mut self, params: &str, private: bool, final_character: char) {
        let values: Vec<usize> = params
            .split(';')
            .map(|part| part.parse::<usize>().unwrap_or(0))
            .collect();
        let at = |index: usize, default: usize| -> usize {
            values
                .get(index)
                .copied()
                .filter(|value| *value != 0)
                .unwrap_or(default)
        };
        if private {
            for value in values.iter().copied().filter(|value| *value != 0) {
                if value == 1049 || value == 1047 || value == 1048 {
                    match final_character {
                        'h' => self.enter_alternate(value == 1049),
                        'l' => self.leave_alternate(value == 1049),
                        _ => {}
                    }
                }
            }
            return;
        }
        match final_character {
            'H' | 'f' => {
                let row = at(0, 1).saturating_sub(1).min(self.rows.saturating_sub(1));
                let col = at(1, 1).saturating_sub(1).min(self.cols.saturating_sub(1));
                let state = self.state_mut();
                state.cursor_y = row;
                state.cursor_x = col;
            }
            'A' => {
                let state = self.state_mut();
                state.cursor_y = state.cursor_y.saturating_sub(at(0, 1));
            }
            'B' => {
                let rows = self.rows;
                let state = self.state_mut();
                state.cursor_y = (state.cursor_y + at(0, 1)).min(rows.saturating_sub(1));
            }
            'C' => {
                let cols = self.cols;
                let state = self.state_mut();
                state.cursor_x = (state.cursor_x + at(0, 1)).min(cols.saturating_sub(1));
            }
            'D' => {
                let state = self.state_mut();
                state.cursor_x = state.cursor_x.saturating_sub(at(0, 1));
            }
            'E' => {
                let rows = self.rows;
                let state = self.state_mut();
                state.cursor_y = (state.cursor_y + at(0, 1)).min(rows.saturating_sub(1));
                state.cursor_x = 0;
            }
            'F' => {
                let state = self.state_mut();
                state.cursor_y = state.cursor_y.saturating_sub(at(0, 1));
                state.cursor_x = 0;
            }
            'G' | '`' => {
                let cols = self.cols;
                self.state_mut().cursor_x = at(0, 1).saturating_sub(1).min(cols.saturating_sub(1))
            }
            'd' => {
                let rows = self.rows;
                self.state_mut().cursor_y = at(0, 1).saturating_sub(1).min(rows.saturating_sub(1))
            }
            'J' => self.erase_display(at(0, 0)),
            'K' => self.erase_line(at(0, 0)),
            'L' => self.insert_lines(at(0, 1)),
            'M' => self.delete_lines(at(0, 1)),
            'P' => self.delete_chars(at(0, 1)),
            '@' => self.insert_chars(at(0, 1)),
            'X' => self.erase_chars(at(0, 1)),
            'S' => self.scroll_up(at(0, 1)),
            'T' => self.scroll_down(at(0, 1)),
            'r' => {
                let top = at(0, 1).saturating_sub(1).min(self.rows.saturating_sub(1));
                let bottom = at(1, self.rows)
                    .saturating_sub(1)
                    .min(self.rows.saturating_sub(1));
                if top < bottom {
                    let state = self.state_mut();
                    state.scroll_top = top;
                    state.scroll_bottom = bottom;
                    state.cursor_x = 0;
                    state.cursor_y = 0;
                }
            }
            's' => {
                let state = self.state();
                self.saved_cursor = Some((state.cursor_x, state.cursor_y));
            }
            'u' => {
                if let Some((x, y)) = self.saved_cursor {
                    let cols = self.cols;
                    let rows = self.rows;
                    let state = self.state_mut();
                    state.cursor_x = x.min(cols.saturating_sub(1));
                    state.cursor_y = y.min(rows.saturating_sub(1));
                }
            }
            _ => {}
        }
    }

    fn erase_display(&mut self, mode: usize) {
        let viewport_start = self.state().rows.len().saturating_sub(self.rows);
        let cursor_row = viewport_start + self.state().cursor_y;
        match mode {
            0 => {
                self.erase_line_from_cursor(cursor_row);
                for row in cursor_row + 1..self.state().rows.len() {
                    self.state_mut().rows[row].clear();
                }
            }
            1 => {
                for row in viewport_start..cursor_row {
                    self.state_mut().rows[row].clear();
                }
                let x = self.state().cursor_x;
                if let Some(row) = self.state_mut().rows.get_mut(cursor_row) {
                    row.clear_range(0, x + 1);
                }
            }
            2 | 3 => {
                let len = self.state().rows.len();
                for row in viewport_start..len {
                    self.state_mut().rows[row].clear();
                }
                if mode == 3 && self.active == TerminalBufferKind::Normal {
                    let rows_count = self.rows;
                    let state = self.state_mut();
                    let remove = state.rows.len().saturating_sub(rows_count);
                    state.rows.drain(..remove);
                    state.origin += remove;
                }
            }
            _ => {}
        }
    }

    fn erase_line_from_cursor(&mut self, cursor_row: usize) {
        let x = self.state().cursor_x;
        let cols = self.cols;
        if let Some(row) = self.state_mut().rows.get_mut(cursor_row) {
            row.clear_range(x, cols);
        }
    }

    fn erase_line(&mut self, mode: usize) {
        let viewport_start = self.state().rows.len().saturating_sub(self.rows);
        let cursor_row = viewport_start + self.state().cursor_y;
        let x = self.state().cursor_x;
        match mode {
            0 => self.erase_line_from_cursor(cursor_row),
            1 => {
                if let Some(row) = self.state_mut().rows.get_mut(cursor_row) {
                    row.clear_range(0, x + 1);
                }
            }
            2 => {
                if let Some(row) = self.state_mut().rows.get_mut(cursor_row) {
                    row.clear();
                }
            }
            _ => {}
        }
    }

    fn insert_lines(&mut self, count: usize) {
        let rows_count = self.rows;
        let cols = self.cols;
        let viewport_start = self.state().rows.len().saturating_sub(rows_count);
        let row = viewport_start + self.state().cursor_y;
        let bottom = viewport_start + self.state().scroll_bottom;
        for _ in 0..count {
            if row <= bottom && bottom < self.state().rows.len() {
                self.state_mut().rows.remove(bottom);
                self.state_mut()
                    .rows
                    .insert(row, TerminalBufferRow::blank(cols));
            }
        }
    }

    fn delete_lines(&mut self, count: usize) {
        let rows_count = self.rows;
        let cols = self.cols;
        let viewport_start = self.state().rows.len().saturating_sub(rows_count);
        let row = viewport_start + self.state().cursor_y;
        let bottom = viewport_start + self.state().scroll_bottom;
        for _ in 0..count {
            if row <= bottom && bottom < self.state().rows.len() {
                self.state_mut().rows.remove(row);
                self.state_mut()
                    .rows
                    .insert(bottom, TerminalBufferRow::blank(cols));
            }
        }
    }

    fn insert_chars(&mut self, count: usize) {
        let rows_count = self.rows;
        let cols = self.cols;
        let viewport_start = self.state().rows.len().saturating_sub(rows_count);
        let row = viewport_start + self.state().cursor_y;
        let x = self.state().cursor_x;
        if let Some(line) = self.state_mut().rows.get_mut(row) {
            for _ in 0..count.min(cols.saturating_sub(x)) {
                line.cells.insert(x, Cell::default());
                line.cells.truncate(cols);
            }
        }
    }

    fn delete_chars(&mut self, count: usize) {
        let rows_count = self.rows;
        let cols = self.cols;
        let viewport_start = self.state().rows.len().saturating_sub(rows_count);
        let row = viewport_start + self.state().cursor_y;
        let x = self.state().cursor_x;
        if let Some(line) = self.state_mut().rows.get_mut(row) {
            for _ in 0..count.min(cols.saturating_sub(x)) {
                if x < line.cells.len() {
                    line.cells.remove(x);
                }
                line.cells.push(Cell::default());
            }
        }
    }

    fn erase_chars(&mut self, count: usize) {
        let rows_count = self.rows;
        let viewport_start = self.state().rows.len().saturating_sub(rows_count);
        let row = viewport_start + self.state().cursor_y;
        let x = self.state().cursor_x;
        if let Some(line) = self.state_mut().rows.get_mut(row) {
            line.clear_range(x, x + count);
        }
    }

    fn enter_alternate(&mut self, clear: bool) {
        if self.active == TerminalBufferKind::Alternate {
            return;
        }
        self.saved_cursor = Some((self.normal.cursor_x, self.normal.cursor_y));
        if clear {
            self.alternate = BufferState::new(self.cols, self.rows);
        }
        self.active = TerminalBufferKind::Alternate;
    }

    fn leave_alternate(&mut self, restore_cursor: bool) {
        if self.active == TerminalBufferKind::Normal {
            return;
        }
        self.active = TerminalBufferKind::Normal;
        if restore_cursor {
            if let Some((x, y)) = self.saved_cursor {
                self.normal.cursor_x = x.min(self.cols.saturating_sub(1));
                self.normal.cursor_y = y.min(self.rows.saturating_sub(1));
            }
        }
    }
}

/// A stable logical-line marker. Mark disposal is explicit even though rendering reads only position.
#[derive(Clone, Debug)]
pub struct TerminalScreenMark {
    kind: TerminalBufferKind,
    absolute_row: usize,
    disposed: bool,
}

impl TerminalScreenMark {
    pub fn dispose(&mut self) {
        self.disposed = true;
    }

    pub fn disposed(&self) -> bool {
        self.disposed
    }
}

fn char_width(character: char) -> usize {
    if character == '\0'
        || character.is_control()
        || is_combining_mark(character)
        || is_variation_selector(character)
    {
        0
    } else if ('\u{1100}'..='\u{115f}').contains(&character)
        || ('\u{2e80}'..='\u{a4cf}').contains(&character)
        || ('\u{ac00}'..='\u{d7a3}').contains(&character)
        || ('\u{f900}'..='\u{faff}').contains(&character)
        || ('\u{fe30}'..='\u{fe6f}').contains(&character)
        || ('\u{ff00}'..='\u{ff60}').contains(&character)
        || ('\u{ffe0}'..='\u{ffe6}').contains(&character)
        || ('\u{1f300}'..='\u{1f64f}').contains(&character)
        || ('\u{1f900}'..='\u{1f9ff}').contains(&character)
    {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_newest_relative_and_byte_bounded() {
        let lines = vec![
            "first".into(),
            "second".into(),
            "third".into(),
            "fourth".into(),
        ];
        assert_eq!(
            page_lines(
                &lines,
                TerminalScreenRequest {
                    offset: 0,
                    count: 2,
                    max_bytes: 1000
                }
            ),
            TerminalScreenPage {
                text: "third\nfourth".into(),
                total_lines: 4,
                line_begin: 0,
                line_end: 2,
                truncated: false
            }
        );
        assert_eq!(
            page_lines(
                &lines,
                TerminalScreenRequest {
                    offset: 0,
                    count: 4,
                    max_bytes: 12
                }
            )
            .text,
            "third\nfourth"
        );
        assert_eq!(
            page_lines(
                &["前缀终端".into()],
                TerminalScreenRequest {
                    offset: 0,
                    count: 1,
                    max_bytes: 7
                }
            )
            .text,
            "终端"
        );
    }

    #[test]
    fn carriage_rewrites_wrap_and_wide_text_render_logically() {
        let mut terminal = TerminalEmulator::new(20, 6, 100);
        terminal.write(
            "$ make\r\nprogress 10%\rprogress 100%\r\n0123456789012345678901234\r\n终端输出\r\n$ ",
        );
        let buffer = terminal.buffer();
        let end = last_content_row(&buffer) as usize + 1;
        assert_eq!(
            render_lines(&buffer, 0, end),
            vec![
                "$ make",
                "progress 100%",
                "0123456789012345678901234",
                "终端输出",
                "$"
            ]
        );
    }

    #[test]
    fn alternate_screen_is_rendered_without_normal_scrollback() {
        let mut terminal = TerminalEmulator::new(20, 6, 100);
        terminal.write("history\r\n\x1b[?1049h\x1b[Hfull screen app");
        assert_eq!(terminal.active_kind(), TerminalBufferKind::Alternate);
        let buffer = terminal.buffer();
        let end = last_content_row(&buffer) as usize + 1;
        assert_eq!(render_lines(&buffer, 0, end), vec!["full screen app"]);
    }
}
