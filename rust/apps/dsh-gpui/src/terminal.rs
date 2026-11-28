//! Native terminal-controller integration support.
//!
//! The Host terminal-controller owns terminal processes. This module owns the
//! native shell's persistent browser-storage seam and the emulator projection
//! that turns the controller's ordered frames into GPUI-visible screen state.

use std::collections::BTreeMap;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use dsh_api_terminal_controller::units::u004b::types::{
    TerminalCell, TerminalCellColor, TerminalCellStyle, TerminalFrame, TerminalParty,
    TerminalProcessState as HostProcessState, TerminalRow, TerminalSandboxMode as HostSandboxMode,
    TerminalStyledScreen,
};
use dsh_api_terminal_controller::units::u004c::model::{
    TerminalView, TerminalViewIssue as HostIssue, TerminalViewPhase as HostPhase,
    TerminalViewState as HostViewState,
};
use dsh_api_terminal_controller::units::u004c::storage::KeyValueStorage;
use dsh_client_ui_sidebar_terminal::units::u168c::{
    SandboxMode, TerminalIssue, TerminalPhase, TerminalProcessState, TerminalScrollFollow,
    TerminalTheme, TerminalViewState,
};

/// Conservative Host-limit fallback used before environment discovery completes.
pub const MAX_COLS: u16 = 256;
/// Conservative row-limit fallback used before environment discovery completes.
pub const MAX_ROWS: u16 = 128;

/// JSON-file implementation of the browser `localStorage` seam used by the
/// converted terminal client. Writes are atomic replacements; a corrupt or
/// unavailable file behaves like unavailable browser storage and never blocks
/// terminal startup.
pub struct FileKeyValueStorage {
    path: PathBuf,
    values: Mutex<BTreeMap<String, String>>,
}

impl FileKeyValueStorage {
    pub fn new(path: impl AsRef<Path>) -> Arc<Self> {
        let path = path.as_ref().to_path_buf();
        let values = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<BTreeMap<String, String>>(&raw).ok())
            .unwrap_or_default();
        Arc::new(Self {
            path,
            values: Mutex::new(values),
        })
    }

    fn persist(&self, values: &BTreeMap<String, String>) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let raw = serde_json::to_string_pretty(values).map_err(|error| error.to_string())?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, raw).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &self.path).map_err(|error| error.to_string())
    }
}

impl KeyValueStorage for FileKeyValueStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.values
            .lock()
            .expect("terminal file storage poisoned")
            .get(key)
            .cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let mut values = self
            .values
            .lock()
            .expect("terminal file storage poisoned")
            .clone();
        values.insert(key.to_owned(), value.to_owned());
        self.persist(&values)?;
        *self.values.lock().expect("terminal file storage poisoned") = values;
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), String> {
        let mut values = self
            .values
            .lock()
            .expect("terminal file storage poisoned")
            .clone();
        if values.remove(key).is_none() {
            return Ok(());
        }
        self.persist(&values)?;
        *self.values.lock().expect("terminal file storage poisoned") = values;
        Ok(())
    }

    fn keys(&self) -> Vec<String> {
        self.values
            .lock()
            .expect("terminal file storage poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

/// OSC observations needed by presentation but not applied to vt100's cell grid.
/// Color programs use OSC 4/10-12/104/110-112; xterm observes the same commands
/// without letting them replace product defaults.
#[derive(Default)]
struct TerminalCallbacks {
    theme: TerminalTheme,
}

impl vt100::Callbacks for TerminalCallbacks {
    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        let Some((code, data)) = params.split_first() else {
            return;
        };
        let Ok(code) = std::str::from_utf8(code).unwrap_or("").parse::<u16>() else {
            return;
        };
        let data = data
            .iter()
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect::<Vec<_>>()
            .join(";");
        self.theme.osc(code, &data);
    }
}

type EmulatorParser = vt100::Parser<TerminalCallbacks>;

fn parser(cols: usize, rows: usize, scrollback: usize) -> EmulatorParser {
    vt100::Parser::new_with_callbacks(
        NonZeroU16::new(rows.max(1) as u16).expect("terminal rows"),
        NonZeroU16::new(cols.max(2) as u16).expect("terminal cols"),
        scrollback,
        TerminalCallbacks::default(),
    )
}

fn convert_color(color: vt100::Color) -> TerminalCellColor {
    match color {
        vt100::Color::Default => TerminalCellColor::Default,
        vt100::Color::Idx(index) => TerminalCellColor::Indexed { index },
        vt100::Color::Rgb(red, green, blue) => TerminalCellColor::Rgb { red, green, blue },
    }
}

fn capture_row(screen: &vt100::Screen, row: u16, cols: u16) -> TerminalRow {
    let mut cells = Vec::with_capacity(usize::from(cols));
    for col in 0..cols {
        let Some(cell) = screen.cell(row, col) else {
            continue;
        };
        cells.push(TerminalCell {
            text: cell.contents().to_owned(),
            width: if cell.is_wide() { 2 } else { 1 },
            continuation: cell.is_wide_continuation(),
            style: TerminalCellStyle {
                foreground: convert_color(cell.fgcolor()),
                background: convert_color(cell.bgcolor()),
                bold: cell.bold(),
                dim: cell.dim(),
                italic: cell.italic(),
                underline: cell.underline(),
                inverse: cell.inverse(),
            },
        });
    }
    while cells.last().is_some_and(|cell| {
        cell.text.is_empty() && !cell.continuation && cell.style == TerminalCellStyle::default()
    }) {
        cells.pop();
    }
    TerminalRow {
        cells,
        wrapped: screen.row_wrapped(row),
    }
}

/// Capture exact physical rows across the bounded retained buffer, restoring
/// the live viewport before returning.
fn capture_styled_screen(parser: &mut EmulatorParser) -> TerminalStyledScreen {
    let (viewport_rows, cols) = parser.screen().size();
    let viewport_rows = viewport_rows.get();
    let cols = cols.get();
    let viewport_rows_usize = usize::from(viewport_rows);
    let scrollback_len = parser.screen().scrollback_len();
    let mut rows = Vec::with_capacity(scrollback_len + viewport_rows_usize);
    if scrollback_len > 0 && viewport_rows_usize > 0 {
        let chunks = scrollback_len.div_ceil(viewport_rows_usize);
        for chunk in 0..chunks {
            let offset = scrollback_len - chunk * viewport_rows_usize;
            parser.screen_mut().set_scrollback(offset);
            let visible_scrollback = offset.min(viewport_rows_usize);
            for row in 0..visible_scrollback {
                rows.push(capture_row(parser.screen(), row as u16, cols));
            }
        }
    }
    parser.screen_mut().set_scrollback(0);
    for row in 0..viewport_rows {
        rows.push(capture_row(parser.screen(), row, cols));
    }
    let (cursor_row, cursor_col) = parser.screen().cursor_position();
    TerminalStyledScreen {
        rows,
        scrollback_len,
        cursor_row: scrollback_len + usize::from(cursor_row),
        cursor_col: usize::from(cursor_col),
        cursor_hidden: parser.screen().hide_cursor(),
    }
}

fn capture_encoded_screen(parser: &EmulatorParser) -> String {
    let mut encoded = String::new();
    let mut capture = vt100::capture::BasicFormattedCaptureState::new();
    let _ = parser.screen().write_contents_formatted_basic(
        &mut encoded,
        vt100::capture::BasicFormattedCaptureRange::Full(&mut capture),
    );
    encoded
}

/// Per-occurrence emulator and mount ownership for one controller view.
pub struct TerminalPresentation {
    parser: EmulatorParser,
    acknowledged_revision: u64,
    resize_pending: Option<(usize, usize)>,
    scroll_follow: TerminalScrollFollow,
    detach: Option<Box<dyn FnOnce()>>,
}

impl Default for TerminalPresentation {
    fn default() -> Self {
        Self {
            parser: parser(80, 24, 0),
            acknowledged_revision: 0,
            resize_pending: None,
            scroll_follow: TerminalScrollFollow::default(),
            detach: None,
        }
    }
}

impl TerminalPresentation {
    /// Mount the controller view once for this sidebar occurrence. The returned
    /// detach ownership stays with the presentation, so hiding a tab never
    /// accidentally terminates its Host process.
    pub fn mount(&mut self, view: &Arc<TerminalView>) {
        if self.detach.is_none() {
            self.detach = Some(view.mount());
        }
    }

    /// Detach the UI attachment while leaving the Host process retained.
    pub fn unmount(&mut self) {
        if let Some(detach) = self.detach.take() {
            detach();
        }
    }

    /// Apply the oldest unacknowledged controller frame exactly once. vt100
    /// parsing is synchronous in the native renderer, so acknowledgement is
    /// issued only after the complete frame has entered the emulator.
    pub fn apply_render(&mut self, view: &TerminalView, state: &HostViewState) -> bool {
        let Some(render) = state.render.clone() else {
            return false;
        };
        if render.revision <= self.acknowledged_revision {
            return false;
        }
        match render.frame {
            TerminalFrame::Snapshot {
                screen,
                info,
                input_window: _,
                ..
            } => {
                let scrollback = state.environment.as_ref().map_or(0, |env| env.scrollback);
                self.parser = parser(info.cols, info.rows, scrollback);
                self.parser.process(screen.as_bytes());
                if self.resize_pending == Some((info.cols, info.rows)) {
                    self.resize_pending = None;
                }
            }
            TerminalFrame::Output { data, .. } => {
                if let Some(info) = state.info.as_ref() {
                    self.resize_local(info.cols, info.rows);
                    if self.resize_pending == Some((info.cols, info.rows)) {
                        self.resize_pending = None;
                    }
                }
                self.parser.process(data.as_bytes());
            }
            TerminalFrame::State { .. } | TerminalFrame::Ack { .. } => {}
        }
        self.acknowledged_revision = render.revision;
        view.acknowledge(render.revision);
        true
    }

    /// Resize the local emulator before sending the corresponding controller
    /// resize, matching xterm's fit ordering in the oracle.
    pub fn resize_host(&mut self, cols: usize, rows: usize) {
        self.resize_pending = Some((cols, rows));
        self.resize_local(cols, rows);
    }

    pub fn resize_pending(&self) -> Option<(usize, usize)> {
        self.resize_pending
    }

    pub fn resize_local(&mut self, cols: usize, rows: usize) {
        self.parser.set_size(
            NonZeroU16::new(rows.max(1) as u16).expect("terminal rows"),
            NonZeroU16::new(cols.max(2) as u16).expect("terminal cols"),
        );
    }

    /// Update bottom-follow state from the current fixed-height scroll viewport.
    pub fn observe_scroll(&mut self, top: f32, bottom: f32) {
        self.scroll_follow.observe(top, bottom);
    }

    pub fn follows_scroll_bottom(&self) -> bool {
        self.scroll_follow.following
    }

    /// Project the controller model and emulator into the platform-neutral
    /// sidebar view-state contract.
    pub fn view_state(&mut self, state: &HostViewState) -> TerminalViewState {
        let info = state.info.as_ref();
        let environment = state.environment.as_ref();
        TerminalViewState {
            phase: match state.phase {
                HostPhase::Idle => TerminalPhase::Idle,
                HostPhase::Loading => TerminalPhase::Loading,
                HostPhase::Creating => TerminalPhase::Creating,
                HostPhase::Connecting => TerminalPhase::Connecting,
                HostPhase::Connected => TerminalPhase::Connected,
                HostPhase::Disconnected => TerminalPhase::Disconnected,
                HostPhase::Closing => TerminalPhase::Closing,
                HostPhase::Closed => TerminalPhase::Closed,
                HostPhase::Failed => TerminalPhase::Failed,
            },
            process_state: info.map(|info| match info.state {
                HostProcessState::Running => TerminalProcessState::Running,
                HostProcessState::Exited => TerminalProcessState::Exited,
                HostProcessState::Failed => TerminalProcessState::Failed,
            }),
            exit_code: info.and_then(|info| info.exit_code),
            title: state
                .title
                .clone()
                .or_else(|| info.map(|info| info.title.clone())),
            writable: state.writable,
            error: state
                .error
                .clone()
                .or_else(|| info.and_then(|info| info.error.clone())),
            issue: state.issue.map(|issue| match issue {
                HostIssue::MissingTerminal => TerminalIssue::MissingTerminal,
                HostIssue::InputFull => TerminalIssue::InputFull,
                HostIssue::AttachmentEnded => TerminalIssue::AttachmentEnded,
                HostIssue::InvalidOutput => TerminalIssue::InvalidOutput,
                HostIssue::TerminalLimit => TerminalIssue::TerminalLimit,
            }),
            agent_controlled: info.is_some_and(|info| {
                info.origin == TerminalParty::Agent && info.control == TerminalParty::Agent
            }),
            sandbox_mode: info.and_then(|info| match info.sandbox_mode {
                Some(HostSandboxMode::ReadOnly) => Some(SandboxMode::ReadOnly),
                Some(HostSandboxMode::WorkspaceWrite) => Some(SandboxMode::WorkspaceWrite),
                _ => None,
            }),
            screen_text: self.parser.screen().contents(),
            encoded_output: capture_encoded_screen(&self.parser),
            styled_screen: capture_styled_screen(&mut self.parser),
            theme: self.parser.callbacks().theme.clone(),
            render_revision: state.render.as_ref().map_or(0, |render| render.revision),
            acknowledged_revision: self.acknowledged_revision,
            cols: info.map_or(80, |info| info.cols.min(u16::MAX as usize) as u16),
            rows: info.map_or(24, |info| info.rows.min(u16::MAX as usize) as u16),
            max_cols: environment.map_or(500, |env| env.max_cols.min(u16::MAX as usize) as u16),
            max_rows: environment.map_or(200, |env| env.max_rows.min(u16::MAX as usize) as u16),
        }
    }

    pub fn cursor(&self) -> (usize, usize, bool) {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        (
            screen.scrollback_len() + usize::from(row),
            usize::from(col),
            screen.hide_cursor(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_text(row: &TerminalRow) -> String {
        row.cells
            .iter()
            .filter(|cell| !cell.continuation)
            .map(|cell| {
                if cell.text.is_empty() {
                    " ".to_owned()
                } else {
                    cell.text.clone()
                }
            })
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    #[test]
    fn styled_capture_preserves_sgr_cells_scrollback_order_and_absolute_cursor() {
        let mut emulator = parser(12, 3, 8);
        emulator.process(b"\x1b[31mred\x1b[0m\r\n");
        for index in 0..6 {
            emulator.process(format!("line{index}\r\n").as_bytes());
        }

        let screen = capture_styled_screen(&mut emulator);
        assert!(screen.scrollback_len > 0);
        let texts: Vec<String> = screen.rows.iter().map(row_text).collect();
        let red = texts.iter().position(|text| text.starts_with("red"));
        let line_zero = texts.iter().position(|text| text.starts_with("line0"));
        let line_five = texts.iter().position(|text| text.starts_with("line5"));
        assert!(red < line_zero && line_zero < line_five, "{texts:?}");
        let red_row = &screen.rows[red.expect("red scrollback row")];
        assert!(red_row.cells.iter().any(|cell| {
            cell.text == "r" && cell.style.foreground == TerminalCellColor::Indexed { index: 1 }
        }));
        let red_letters: Vec<_> = red_row
            .cells
            .iter()
            .filter(|cell| !cell.text.is_empty())
            .take(3)
            .collect();
        assert_eq!(
            red_letters
                .iter()
                .map(|cell| cell.text.as_str())
                .collect::<String>(),
            "red"
        );
        assert!(
            red_letters
                .iter()
                .all(|cell| { cell.style.foreground == TerminalCellColor::Indexed { index: 1 } })
        );

        let (viewport_cursor_row, _) = emulator.screen().cursor_position();
        assert_eq!(
            screen.cursor_row,
            screen.scrollback_len + usize::from(viewport_cursor_row)
        );
    }

    #[test]
    fn file_storage_round_trips_shell_preference_records() {
        let directory = std::env::temp_dir().join(format!(
            "dsh-terminal-storage-test-{}",
            uuid::Uuid::new_v4()
        ));
        let path = directory.join("terminal-storage.json");
        let storage = FileKeyValueStorage::new(&path);
        storage.set("dsh.terminal.shell", "/bin/zsh").unwrap();
        drop(storage);
        let storage = FileKeyValueStorage::new(&path);
        assert_eq!(
            storage.get("dsh.terminal.shell").as_deref(),
            Some("/bin/zsh")
        );
        assert!(storage.keys().contains(&"dsh.terminal.shell".to_owned()));
        storage.remove("dsh.terminal.shell").unwrap();
        assert_eq!(storage.get("dsh.terminal.shell"), None);
        let _ = std::fs::remove_dir_all(directory);
    }

    fn test_parser(rows: u16, cols: u16, scrollback: usize) -> EmulatorParser {
        vt100::Parser::new_with_callbacks(
            NonZeroU16::new(rows).expect("rows"),
            NonZeroU16::new(cols).expect("cols"),
            scrollback,
            TerminalCallbacks::default(),
        )
    }

    #[test]
    fn styled_capture_preserves_sgr_colors_encoded_output_and_scrollback() {
        let mut parser = test_parser(5, 40, 20);
        parser.process(b"\x1b[31mred\x1b[0m plain\r\n");
        for line in 1..=12 {
            parser.process(format!("line{line}\r\n").as_bytes());
        }
        let styled = capture_styled_screen(&mut parser);
        assert!(styled.scrollback_len > 0);
        assert!(styled.rows.len() > 5);
        let red = styled
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .find(|cell| cell.text.contains('r'))
            .expect("red cell");
        assert_eq!(
            red.style.foreground,
            TerminalCellColor::Indexed { index: 1 }
        );
        assert_eq!(styled.cursor_row, styled.scrollback_len + 4);
        let encoded = capture_encoded_screen(&parser);
        assert!(encoded.contains("\x1b[31m"));
        assert!(encoded.contains("line1"));
        assert!(encoded.contains("line12"));
    }

    #[test]
    fn osc_palette_sequences_update_the_terminal_theme() {
        let mut parser = test_parser(5, 40, 20);
        parser.process(b"\x1b]4;1;rgb:f/0/0\x07");
        assert_eq!(
            parser.callbacks().theme.indexed.get(&1).map(String::as_str),
            Some("#ff0000")
        );
    }

    #[test]
    fn oracle_derived_rendering_fixtures_match_styled_capture() {
        #[derive(serde::Deserialize)]
        struct FixtureExpect {
            scrollback: Option<bool>,
            #[serde(rename = "encodedContains")]
            encoded_contains: Option<Vec<String>>,
            #[serde(rename = "firstCellText")]
            first_cell_text: Option<String>,
            #[serde(rename = "firstCellIndexedForeground")]
            first_cell_indexed_foreground: Option<u8>,
            #[serde(rename = "firstCellInverse")]
            first_cell_inverse: Option<bool>,
            #[serde(rename = "themeIndexed1")]
            theme_indexed_1: Option<String>,
        }
        #[derive(serde::Deserialize)]
        struct FixtureCase {
            name: String,
            rows: u16,
            cols: u16,
            scrollback: usize,
            input: String,
            expect: FixtureExpect,
        }
        #[derive(serde::Deserialize)]
        struct Fixtures {
            cases: Vec<FixtureCase>,
        }
        let fixtures: Fixtures =
            serde_json::from_str(include_str!("terminal_rendering_fixtures.json"))
                .expect("terminal rendering fixtures parse");
        assert_eq!(fixtures.cases.len(), 3);
        for case in fixtures.cases {
            let mut parser = test_parser(case.rows, case.cols, case.scrollback);
            parser.process(case.input.as_bytes());
            let styled = capture_styled_screen(&mut parser);
            let encoded = capture_encoded_screen(&parser);
            if case.expect.scrollback.unwrap_or(false) {
                assert!(styled.scrollback_len > 0, "{}", case.name);
                assert!(styled.rows.len() > usize::from(case.rows), "{}", case.name);
            }
            for expected in case.expect.encoded_contains.unwrap_or_default() {
                assert!(
                    encoded.contains(&expected),
                    "{} missing {expected:?}",
                    case.name
                );
            }
            if let Some(text) = case.expect.first_cell_text {
                assert_eq!(styled.rows[0].cells[0].text, text, "{}", case.name);
            }
            if let Some(index) = case.expect.first_cell_indexed_foreground {
                assert_eq!(
                    styled.rows[0].cells[0].style.foreground,
                    TerminalCellColor::Indexed { index },
                    "{}",
                    case.name
                );
            }
            if let Some(inverse) = case.expect.first_cell_inverse {
                assert_eq!(
                    styled.rows[0].cells[0].style.inverse, inverse,
                    "{}",
                    case.name
                );
            }
            if let Some(color) = case.expect.theme_indexed_1 {
                assert_eq!(
                    parser.callbacks().theme.indexed.get(&1).map(String::as_str),
                    Some(color.as_str()),
                    "{}",
                    case.name
                );
            }
        }
    }

    #[test]
    fn scrollback_capacity_bounds_retained_rows_under_output_growth() {
        let mut parser = test_parser(5, 40, 20);
        for line in 0..1_000 {
            parser.process(format!("line{line}\r\n").as_bytes());
        }
        let styled = capture_styled_screen(&mut parser);
        assert_eq!(styled.scrollback_len, 20);
        assert_eq!(styled.rows.len(), 25);
    }
}
