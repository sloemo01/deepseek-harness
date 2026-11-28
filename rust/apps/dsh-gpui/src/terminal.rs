//! Native user-terminal runtime wiring.
//!
//! This module is application integration glue over the real cross-platform
//! PTY provider and the `vt100` terminal emulator. It intentionally owns no
//! sidebar presentation; the shell maps snapshots into the terminal unit's
//! view-state contract.

use dsh_api_terminal_controller::units::u004b::signal::CancelToken;
use dsh_api_terminal_controller::units::u004b::types::{
    RemoteUplinkWindow, SessionId, TerminalCell, TerminalCellColor, TerminalCellStyle,
    TerminalCreateRequest, TerminalEnvironment, TerminalFrame, TerminalInput,
    TerminalParty as WireTerminalParty, TerminalProcessState as WireProcessState,
    TerminalRetentionFrame, TerminalRow, TerminalShell as WireTerminalShell, TerminalStyledScreen,
    WebTerminalId, WebTerminalInfo,
};
use dsh_api_terminal_controller::units::u004c::remote::{
    RemoteOutput, TerminalAttachmentStream, TerminalRemote,
};
use dsh_api_terminal_controller::units::u004c::storage::KeyValueStorage;
use dsh_client_ui_sidebar_terminal::units::u168c::TerminalTheme;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

pub const MAX_TERMINALS: usize = 8;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_COLS: u16 = 500;
pub const MAX_ROWS: u16 = 200;
pub const SCROLLBACK_ROWS: usize = 1000;
pub const MAX_PENDING_EVENTS: usize = 128;
pub const MAX_QUEUED_INPUT_BYTES: usize = 2 * 1024 * 1024;
pub const TERMINAL_SHUTDOWN_TIMEOUT_MS: u64 = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalShell {
    pub path: String,
    pub args: Vec<String>,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    Exited,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalParty {
    User,
    Agent,
}

#[derive(Clone, Debug)]
pub struct TerminalSnapshot {
    pub id: String,
    pub title: String,
    pub shell: TerminalShell,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub state: ProcessState,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub origin: TerminalParty,
    pub control: TerminalParty,
    pub sandbox_mode: Option<dsh_api_terminal_controller::units::u004b::types::TerminalSandboxMode>,
    pub screen: String,
    /// Full ANSI/SGR screen capture, including retained normal-buffer scrollback.
    pub encoded_output: String,
    /// Physical styled rows in scrollback-then-viewport order.
    pub styled_screen: TerminalStyledScreen,
    /// OSC palette state observed with the output generation.
    pub theme: TerminalTheme,
    pub revision: u64,
    pub pid: Option<u32>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_hidden: bool,
    pub input_bytes: u64,
    pub input_acknowledged_bytes: u64,
    pub output_bytes: u64,
}

#[derive(Clone, Debug)]
pub enum TerminalEvent {
    Output(String, Vec<u8>, u64),
    State(String),
}

/// Fan-out used by the local stream transport. The window pump keeps the primary
/// receiver while terminal-controller attachments subscribe to the same process events.
#[derive(Clone)]
pub struct TerminalEventBus {
    primary: SyncSender<TerminalEvent>,
    subscribers: Arc<Mutex<Vec<SyncSender<TerminalEvent>>>>,
}

impl TerminalEventBus {
    fn new(primary: SyncSender<TerminalEvent>) -> Self {
        Self {
            primary,
            subscribers: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn send(&self, event: TerminalEvent) -> bool {
        let accepted = self.primary.try_send(event.clone()).is_ok();
        self.subscribers
            .lock()
            .expect("terminal event subscribers")
            .retain(|subscriber| subscriber.try_send(event.clone()).is_ok());
        accepted
    }

    fn subscribe(&self) -> Receiver<TerminalEvent> {
        let (sender, receiver) = sync_channel(MAX_PENDING_EVENTS);
        self.subscribers
            .lock()
            .expect("terminal event subscribers")
            .push(sender);
        receiver
    }
}

struct InputQueueState {
    chunks: VecDeque<Vec<u8>>,
    bytes: usize,
    closed: bool,
}

struct InputQueue {
    state: Mutex<InputQueueState>,
    wake: Condvar,
}

impl InputQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(InputQueueState {
                chunks: VecDeque::new(),
                bytes: 0,
                closed: false,
            }),
            wake: Condvar::new(),
        }
    }

    fn push(&self, data: &[u8]) -> Result<(), String> {
        let mut state = self.state.lock().expect("terminal input queue");
        if state.closed {
            return Err("terminal input is closed".into());
        }
        if state.bytes + data.len() > MAX_QUEUED_INPUT_BYTES {
            return Err("terminal input queue is full".into());
        }
        state.bytes += data.len();
        state.chunks.push_back(data.to_vec());
        drop(state);
        self.wake.notify_one();
        Ok(())
    }

    fn pop(&self) -> Option<Vec<u8>> {
        let mut state = self.state.lock().expect("terminal input queue");
        loop {
            if let Some(chunk) = state.chunks.pop_front() {
                state.bytes = state.bytes.saturating_sub(chunk.len());
                return Some(chunk);
            }
            if state.closed {
                return None;
            }
            state = self.wake.wait(state).expect("terminal input queue");
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().expect("terminal input queue");
        state.closed = true;
        state.chunks.clear();
        state.bytes = 0;
        drop(state);
        self.wake.notify_all();
    }

    fn is_closed(&self) -> bool {
        self.state.lock().expect("terminal input queue").closed
    }
}

struct SharedState {
    parser: vt100::Parser<TitleCallback>,
    title: String,
    state: ProcessState,
    exit_code: Option<i32>,
    error: Option<String>,
    cols: u16,
    rows: u16,
    revision: u64,
    pid: Option<u32>,
    input_bytes: u64,
    input_acknowledged_bytes: u64,
    output_bytes: u64,
}

struct TitleCallback {
    title: Arc<Mutex<Option<String>>>,
    theme: Arc<Mutex<TerminalTheme>>,
}

impl vt100::Callbacks for TitleCallback {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        *self.title.lock().expect("terminal title") =
            Some(String::from_utf8_lossy(title).into_owned());
    }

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
        self.theme
            .lock()
            .expect("terminal palette")
            .osc(code, &data);
    }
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

/// Capture exact physical rows across the complete retained buffer.
///
/// vt100 exposes scrollback by shifting the visible window. The capture walks non-overlapping
/// scrollback windows oldest-first, then appends the live viewport and always restores the live view.
fn capture_styled_screen(parser: &mut vt100::Parser<TitleCallback>) -> TerminalStyledScreen {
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

fn capture_encoded_screen(parser: &vt100::Parser<TitleCallback>) -> String {
    let mut encoded = String::new();
    let mut capture = vt100::capture::BasicFormattedCaptureState::new();
    let _ = parser.screen().write_contents_formatted_basic(
        &mut encoded,
        vt100::capture::BasicFormattedCaptureRange::Full(&mut capture),
    );
    encoded
}

pub struct NativeTerminal {
    shared: Arc<Mutex<SharedState>>,
    master: Arc<Mutex<Box<dyn MasterPty>>>,
    input_queue: Arc<InputQueue>,
    killer: Arc<Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>>,
    shutdown_started: AtomicBool,
    pub id: String,
    pub shell: TerminalShell,
    pub cwd: String,
    pub origin: TerminalParty,
    pub control: Arc<Mutex<TerminalParty>>,
    pub sandbox_mode: Option<dsh_api_terminal_controller::units::u004b::types::TerminalSandboxMode>,
}

impl Drop for NativeTerminal {
    fn drop(&mut self) {
        self.close();
    }
}

impl NativeTerminal {
    fn spawn(
        id: String,
        shell: TerminalShell,
        cwd: PathBuf,
        cols: u16,
        rows: u16,
        events: TerminalEventBus,
        session: &str,
        origin: TerminalParty,
        sandbox_mode: Option<dsh_api_terminal_controller::units::u004b::types::TerminalSandboxMode>,
    ) -> Result<Self, String> {
        let size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|error| format!("open PTY: {error}"))?;
        let mut command = CommandBuilder::new(&shell.path);
        command.args(shell.args.iter().map(String::as_str));
        command.cwd(&cwd);
        command.env("TERM", "xterm-256color");
        command.env("DSH_SESSION_ID", session);
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| format!("spawn {}: {error}", shell.path))?;
        let pid = child.process_id();
        let killer = child.clone_killer();
        let mut child = child;
        let master: Box<dyn MasterPty> = pair.master;
        let mut reader = master
            .try_clone_reader()
            .map_err(|error| format!("clone PTY reader: {error}"))?;
        let writer = master
            .take_writer()
            .map_err(|error| format!("take PTY writer: {error}"))?;
        let input_queue = Arc::new(InputQueue::new());
        let osc_title = Arc::new(Mutex::new(None));
        let osc_theme = Arc::new(Mutex::new(TerminalTheme::default()));
        let rows_nz = NonZeroU16::new(rows.max(1)).expect("terminal rows");
        let cols_nz = NonZeroU16::new(cols.max(2)).expect("terminal cols");
        let parser = vt100::Parser::new_with_callbacks(
            rows_nz,
            cols_nz,
            SCROLLBACK_ROWS,
            TitleCallback {
                title: osc_title.clone(),
                theme: osc_theme,
            },
        );
        let shared = Arc::new(Mutex::new(SharedState {
            parser,
            title: shell.name.clone(),
            state: ProcessState::Running,
            exit_code: None,
            error: None,
            cols,
            rows,
            revision: 0,
            pid,
            input_bytes: 0,
            input_acknowledged_bytes: 0,
            output_bytes: 0,
        }));

        {
            let shared = shared.clone();
            let event_id = id.clone();
            let events = events.clone();
            thread::Builder::new()
                .name(format!("dsh-terminal-read-{id}"))
                .spawn(move || {
                    let mut buffer = [0_u8; 8192];
                    loop {
                        match reader.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(count) => {
                                let mut state = shared.lock().expect("terminal state");
                                state.parser.process(&buffer[..count]);
                                let title = state
                                    .parser
                                    .callbacks()
                                    .title
                                    .lock()
                                    .expect("terminal title")
                                    .clone();
                                if let Some(title) = title.filter(|title| !title.trim().is_empty())
                                {
                                    state.title = title.chars().take(120).collect();
                                }
                                state.output_bytes += count as u64;
                                state.revision += 1;
                                let revision = state.revision;
                                drop(state);
                                let _ = events.send(TerminalEvent::Output(
                                    event_id.clone(),
                                    buffer[..count].to_vec(),
                                    revision,
                                ));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|error| format!("start PTY reader: {error}"))?;
        }
        let writer = Arc::new(Mutex::new(writer));
        {
            let writer_thread = writer.clone();
            let writer_queue = input_queue.clone();
            let writer_shared = shared.clone();
            thread::Builder::new()
                .name(format!("dsh-terminal-write-{id}"))
                .spawn(move || {
                    while let Some(chunk) = writer_queue.pop() {
                        let mut offset = 0;
                        while offset < chunk.len() && !writer_queue.is_closed() {
                            let result = {
                                let mut writer = writer_thread.lock().expect("terminal writer");
                                writer.write(&chunk[offset..])
                            };
                            match result {
                                Ok(0) => break,
                                Ok(count) => offset += count,
                                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                    thread::sleep(std::time::Duration::from_millis(5));
                                }
                                Err(error) => {
                                    let mut state = writer_shared.lock().expect("terminal state");
                                    if state.error.is_none() {
                                        state.error =
                                            Some(format!("write terminal input: {error}"));
                                    }
                                    drop(state);
                                    writer_queue.close();
                                    break;
                                }
                            }
                        }
                        if offset == chunk.len() {
                            writer_shared
                                .lock()
                                .expect("terminal state")
                                .input_acknowledged_bytes += chunk.len() as u64;
                        }
                    }
                })
                .map_err(|error| format!("start PTY writer: {error}"))?;
        }
        {
            let shared = shared.clone();
            let event_id = id.clone();
            thread::Builder::new()
                .name(format!("dsh-terminal-wait-{id}"))
                .spawn(move || {
                    let result = child.wait();
                    let mut state = shared.lock().expect("terminal state");
                    match result {
                        Ok(status) => {
                            state.state = ProcessState::Exited;
                            state.exit_code =
                                (status.signal().is_none()).then_some(status.exit_code() as i32);
                        }
                        Err(error) => {
                            state.state = ProcessState::Failed;
                            state.error = Some(error.to_string());
                        }
                    }
                    state.revision += 1;
                    drop(state);
                    let _ = events.send(TerminalEvent::State(event_id));
                })
                .map_err(|error| format!("start PTY waiter: {error}"))?;
        }

        Ok(Self {
            shared,
            master: Arc::new(Mutex::new(master)),
            input_queue,
            killer: Arc::new(Mutex::new(killer)),
            shutdown_started: AtomicBool::new(false),
            id,
            shell,
            cwd: cwd.to_string_lossy().into_owned(),
            origin,
            control: Arc::new(Mutex::new(origin)),
            sandbox_mode,
        })
    }

    pub fn snapshot(&self) -> TerminalSnapshot {
        let mut state = self.shared.lock().expect("terminal state");
        let styled_screen = capture_styled_screen(&mut state.parser);
        let encoded_output = capture_encoded_screen(&state.parser);
        let theme = state
            .parser
            .callbacks()
            .theme
            .lock()
            .expect("terminal palette")
            .clone();
        TerminalSnapshot {
            id: self.id.clone(),
            title: state.title.clone(),
            shell: self.shell.clone(),
            cwd: self.cwd.clone(),
            cols: state.cols,
            rows: state.rows,
            state: state.state,
            exit_code: state.exit_code,
            error: state.error.clone(),
            origin: self.origin,
            control: *self.control.lock().expect("terminal control"),
            sandbox_mode: self.sandbox_mode,
            screen: state.parser.screen().contents(),
            encoded_output,
            styled_screen,
            theme,
            revision: state.revision,
            pid: state.pid,
            cursor_row: state.parser.screen().cursor_position().0,
            cursor_col: state.parser.screen().cursor_position().1,
            cursor_hidden: state.parser.screen().hide_cursor(),
            input_bytes: state.input_bytes,
            input_acknowledged_bytes: state.input_acknowledged_bytes,
            output_bytes: state.output_bytes,
        }
    }

    pub fn write(&self, data: &str, typed: bool) -> Result<(), String> {
        if data.len() > MAX_INPUT_BYTES {
            return Err("Terminal input exceeds the configured limit".into());
        }
        let running = self.shared.lock().expect("terminal state").state == ProcessState::Running;
        if !running {
            return Err("not-running".into());
        }
        if typed {
            let mut control = self.control.lock().expect("terminal control");
            if *control == TerminalParty::Agent {
                *control = TerminalParty::User;
            }
        }
        self.input_queue.push(data.as_bytes())?;
        self.shared.lock().expect("terminal state").input_bytes += data.len() as u64;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        if !(2..=MAX_COLS).contains(&cols) || !(1..=MAX_ROWS).contains(&rows) {
            return Err("Terminal dimensions exceed the configured limits".into());
        }
        self.master
            .lock()
            .expect("terminal master")
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| error.to_string())?;
        let mut state = self.shared.lock().expect("terminal state");
        state.parser.set_size(
            NonZeroU16::new(rows).expect("rows"),
            NonZeroU16::new(cols).expect("cols"),
        );
        state.cols = cols;
        state.rows = rows;
        state.revision += 1;
        Ok(())
    }

    pub fn rename(&self, title: &str) {
        let mut state = self.shared.lock().expect("terminal state");
        state.title = title.chars().take(120).collect();
        state.revision += 1;
    }

    pub fn close(&self) {
        self.input_queue.close();
        if self.shutdown_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let pid = self.shared.lock().expect("terminal state").pid;
        let killer = self.killer.clone();
        #[cfg(unix)]
        if let Some(pid) = pid {
            let descendants = descendant_pids(pid);
            signal_tree(pid, &descendants, libc::SIGHUP);
            if let Ok(mut killer) = killer.lock() {
                let _ = killer.kill();
            }
            let killer = killer.clone();
            let name = format!("dsh-terminal-reap-{}", self.id);
            let _ = thread::Builder::new().name(name).spawn(move || {
                escalate_owned_tree(pid, descendants, killer);
            });
            return;
        }
        #[cfg(windows)]
        if let Some(pid) = pid {
            if let Ok(mut killer) = killer.lock() {
                let _ = killer.kill();
            }
            let _ = thread::Builder::new()
                .name(format!("dsh-terminal-reap-{}", self.id))
                .spawn(move || {
                    thread::sleep(std::time::Duration::from_millis(
                        TERMINAL_SHUTDOWN_TIMEOUT_MS,
                    ));
                    let _ = std::process::Command::new("taskkill")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                });
            return;
        }
        if let Ok(mut killer) = killer.lock() {
            let _ = killer.kill();
        }
    }
}

#[cfg(unix)]
fn descendant_pids(root: u32) -> Vec<u32> {
    fn walk(pid: u32, depth: usize, output: &mut Vec<u32>) {
        if depth >= 16 {
            return;
        }
        let Ok(result) = std::process::Command::new("pgrep")
            .args(["-P", &pid.to_string()])
            .output()
        else {
            return;
        };
        for line in String::from_utf8_lossy(&result.stdout).lines() {
            let Ok(child) = line.trim().parse::<u32>() else {
                continue;
            };
            if child == std::process::id() || output.contains(&child) {
                continue;
            }
            walk(child, depth + 1, output);
            output.push(child);
        }
    }
    let mut output = Vec::new();
    walk(root, 0, &mut output);
    output
}

#[cfg(unix)]
fn signal_tree(root: u32, descendants: &[u32], signal: i32) {
    if root == 0 || root == std::process::id() {
        return;
    }
    for pid in descendants {
        if *pid != std::process::id() {
            unsafe {
                libc::kill(*pid as i32, signal);
            }
        }
    }
    unsafe {
        libc::kill(-(root as i32), signal);
        libc::kill(root as i32, signal);
    }
}

#[cfg(unix)]
fn process_tree_exists(root: u32, descendants: &[u32]) -> bool {
    if descendants.iter().any(|pid| process_exists(*pid)) {
        return true;
    }
    if process_exists(root) {
        return true;
    }
    if root == 0 {
        return false;
    }
    let result = unsafe { libc::kill(-(root as i32), 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid as i32, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(unix)]
fn escalate_owned_tree(
    root: u32,
    descendants: Vec<u32>,
    killer: Arc<Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>>,
) {
    let half = TERMINAL_SHUTDOWN_TIMEOUT_MS / 2;
    thread::sleep(std::time::Duration::from_millis(half));
    if process_tree_exists(root, &descendants) {
        signal_tree(root, &descendants, libc::SIGTERM);
        if let Ok(mut killer) = killer.lock() {
            let _ = killer.kill();
        }
    }
    thread::sleep(std::time::Duration::from_millis(
        TERMINAL_SHUTDOWN_TIMEOUT_MS - half,
    ));
    if process_tree_exists(root, &descendants) {
        signal_tree(root, &descendants, libc::SIGKILL);
    }
}

pub struct TerminalManager {
    terminals: BTreeMap<(String, String), Arc<NativeTerminal>>,
    next: u64,
    events_tx: TerminalEventBus,
    events_rx: Receiver<TerminalEvent>,
}

impl Default for TerminalManager {
    fn default() -> Self {
        let (events_tx, events_rx) = sync_channel(MAX_PENDING_EVENTS);
        Self {
            terminals: BTreeMap::new(),
            next: 0,
            events_tx: TerminalEventBus::new(events_tx),
            events_rx,
        }
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        for terminal in self.terminals.values() {
            terminal.close();
        }
    }
}

impl TerminalManager {
    pub fn create(
        &mut self,
        session: &str,
        shell_path: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<String, String> {
        if self
            .terminals
            .keys()
            .filter(|(owner, _)| owner == session)
            .count()
            >= MAX_TERMINALS
        {
            return Err("Session terminal limit reached".into());
        }
        let shell = resolve_shell(shell_path)?;
        let cwd = std::env::current_dir()
            .ok()
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        self.next += 1;
        let id = format!("terminal-{}", self.next);
        let terminal = NativeTerminal::spawn(
            id.clone(),
            shell,
            cwd,
            cols,
            rows,
            self.events_tx.clone(),
            session,
            TerminalParty::User,
            None,
        )?;
        self.terminals
            .insert((session.to_owned(), id.clone()), Arc::new(terminal));
        Ok(id)
    }

    pub fn create_with_id(
        &mut self,
        session: &str,
        id: &str,
        shell_path: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<String, String> {
        if self
            .terminals
            .keys()
            .filter(|(owner, _)| owner == session)
            .count()
            >= MAX_TERMINALS
        {
            return Err("Session terminal limit reached".into());
        }
        if self
            .terminals
            .contains_key(&(session.to_owned(), id.to_owned()))
        {
            return Err("terminal identity is already open".into());
        }
        let shell = resolve_shell(shell_path)?;
        let cwd = std::env::current_dir()
            .ok()
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        let terminal = NativeTerminal::spawn(
            id.to_owned(),
            shell,
            cwd,
            cols,
            rows,
            self.events_tx.clone(),
            session,
            TerminalParty::User,
            None,
        )?;
        self.terminals
            .insert((session.to_owned(), id.to_owned()), Arc::new(terminal));
        Ok(id.to_owned())
    }

    pub fn subscribe_events(&self) -> Receiver<TerminalEvent> {
        self.events_tx.subscribe()
    }

    /// Allocate an agent-controlled terminal. The same inventory, retention, input-transfer,
    /// close and rendering rules apply; only the initial control metadata and sandbox badge differ.
    pub fn create_agent(
        &mut self,
        session: &str,
        shell_path: Option<&str>,
        cols: u16,
        rows: u16,
        sandbox_mode: dsh_api_terminal_controller::units::u004b::types::TerminalSandboxMode,
    ) -> Result<String, String> {
        if self
            .terminals
            .keys()
            .filter(|(owner, _)| owner == session)
            .count()
            >= MAX_TERMINALS
        {
            return Err("Session terminal limit reached".into());
        }
        let shell = resolve_shell(shell_path)?;
        let cwd = std::env::current_dir()
            .ok()
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        self.next += 1;
        let id = format!("terminal-{}", self.next);
        let terminal = NativeTerminal::spawn(
            id.clone(),
            shell,
            cwd,
            cols,
            rows,
            self.events_tx.clone(),
            session,
            TerminalParty::Agent,
            Some(sandbox_mode),
        )?;
        self.terminals
            .insert((session.to_owned(), id.clone()), Arc::new(terminal));
        Ok(id)
    }

    pub fn list(&self, session: &str) -> Vec<TerminalSnapshot> {
        self.terminals
            .iter()
            .filter(|((owner, _), _)| owner == session)
            .map(|(_, terminal)| terminal.snapshot())
            .collect()
    }

    pub fn get(&self, session: &str, id: &str) -> Option<Arc<NativeTerminal>> {
        self.terminals
            .get(&(session.to_owned(), id.to_owned()))
            .cloned()
    }

    pub fn close(&mut self, session: &str, id: &str) -> bool {
        let Some(terminal) = self.terminals.remove(&(session.to_owned(), id.to_owned())) else {
            return false;
        };
        terminal.close();
        true
    }

    pub fn close_all(&mut self) {
        for (_, terminal) in std::mem::take(&mut self.terminals) {
            terminal.close();
        }
    }

    pub fn drain_events(&self) -> Vec<TerminalEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events_rx.try_recv() {
            events.push(event);
        }
        events
    }
}

pub fn discover_shells() -> Vec<TerminalShell> {
    let mut result = Vec::<TerminalShell>::new();
    if let Ok(default) = resolve_shell(None) {
        push_shell(&mut result, default);
    }
    for candidate in ["zsh", "bash", "fish", "pwsh", "powershell", "cmd"] {
        if let Ok(shell) = resolve_shell(Some(candidate)) {
            push_shell(&mut result, shell);
        }
    }
    result
}

fn push_shell(shells: &mut Vec<TerminalShell>, shell: TerminalShell) {
    let kind = shell_kind(&shell.path);
    if !shells
        .iter()
        .any(|existing| shell_kind(&existing.path) == kind)
    {
        shells.push(shell);
    }
}

fn resolve_shell(requested: Option<&str>) -> Result<TerminalShell, String> {
    let path = if let Some(requested) = requested {
        resolve_executable(requested)
            .ok_or_else(|| format!("shell {requested} is not available"))?
    } else if let Some(shell) = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    {
        shell
    } else {
        ["/bin/zsh", "/bin/bash", "/bin/sh"]
            .iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
            .ok_or_else(|| "no interactive shell is available".to_owned())?
    };
    Ok(profile(path))
}

fn profile(path: PathBuf) -> TerminalShell {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let kind = shell_kind(&path.to_string_lossy());
    let args = if kind == "cmd" {
        Vec::new()
    } else if kind == "pwsh" || kind == "powershell" {
        vec!["-NoLogo".into()]
    } else {
        vec!["-i".into()]
    };
    TerminalShell {
        path: path.to_string_lossy().into_owned(),
        args,
        name,
    }
}

fn shell_kind(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.into())
        .to_lowercase()
        .trim_end_matches(".exe")
        .to_owned()
}

fn resolve_executable(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file().then(|| path.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(program))
        .find(|candidate| candidate.is_file())
}

/// Persistent localStorage-compatible profile storage used by the converted terminal model.
///
/// The TypeScript oracle stores shell preference in browser localStorage. GPUI has no browser
/// storage, so the native embedding owns the same nonfatal key/value behavior in a small profile
/// JSON document. Writes are serialized and replaced atomically enough for a single desktop profile.
pub struct ProfileKeyValueStorage {
    path: PathBuf,
    values: Mutex<BTreeMap<String, String>>,
}

impl ProfileKeyValueStorage {
    pub fn new() -> Self {
        let root = if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(PathBuf::from).map(|home| {
                home.join("Library")
                    .join("Application Support")
                    .join("DeepSeek Harness")
            })
        } else if cfg!(windows) {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .map(|root| root.join("DeepSeek Harness"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
                })
                .map(|root| root.join("deepseek-harness"))
        };
        let path = root
            .unwrap_or_else(|| PathBuf::from("."))
            .join("terminal-client-storage.json");
        let values = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<BTreeMap<String, String>>(&text).ok())
            .unwrap_or_default();
        Self {
            path,
            values: Mutex::new(values),
        }
    }

    fn persist(&self, values: &BTreeMap<String, String>) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let temporary = self.path.with_extension("json.tmp");
        let text = serde_json::to_string(values).map_err(|error| error.to_string())?;
        std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &self.path).map_err(|error| error.to_string())?;
        Ok(())
    }
}

impl KeyValueStorage for ProfileKeyValueStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.values
            .lock()
            .expect("profile key/value storage poisoned")
            .get(key)
            .cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let mut values = self
            .values
            .lock()
            .expect("profile key/value storage poisoned");
        values.insert(key.to_owned(), value.to_owned());
        self.persist(&values)
    }

    fn remove(&self, key: &str) -> Result<(), String> {
        let mut values = self
            .values
            .lock()
            .expect("profile key/value storage poisoned");
        values.remove(key);
        self.persist(&values)
    }

    fn keys(&self) -> Vec<String> {
        self.values
            .lock()
            .expect("profile key/value storage poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

fn wire_shell(shell: &TerminalShell) -> WireTerminalShell {
    WireTerminalShell {
        path: shell.path.clone(),
        args: shell.args.clone(),
        name: shell.name.clone(),
    }
}

fn wire_party(party: TerminalParty) -> WireTerminalParty {
    match party {
        TerminalParty::User => WireTerminalParty::User,
        TerminalParty::Agent => WireTerminalParty::Agent,
    }
}

fn wire_process_state(state: ProcessState) -> WireProcessState {
    match state {
        ProcessState::Running => WireProcessState::Running,
        ProcessState::Exited => WireProcessState::Exited,
        ProcessState::Failed => WireProcessState::Failed,
    }
}

fn terminal_info(snapshot: &TerminalSnapshot) -> WebTerminalInfo {
    WebTerminalInfo {
        id: snapshot.id.clone(),
        title: snapshot.title.clone(),
        shell: wire_shell(&snapshot.shell),
        cwd: snapshot.cwd.clone(),
        cols: usize::from(snapshot.cols),
        rows: usize::from(snapshot.rows),
        state: wire_process_state(snapshot.state),
        exit_code: snapshot.exit_code,
        error: snapshot.error.clone(),
        origin: wire_party(snapshot.origin),
        control: wire_party(snapshot.control),
        sandbox_mode: snapshot.sandbox_mode,
    }
}

fn terminal_snapshot_frame(snapshot: &TerminalSnapshot) -> TerminalFrame {
    TerminalFrame::Snapshot {
        sequence: snapshot.revision,
        screen: snapshot.screen.clone(),
        info: terminal_info(snapshot),
        writable: snapshot.state == ProcessState::Running,
        encoded_screen: Some(snapshot.encoded_output.clone()),
        styled_screen: Some(snapshot.styled_screen.clone()),
        input_window: Some(RemoteUplinkWindow {
            max_bytes: MAX_INPUT_BYTES,
            frame_overhead_bytes: 64,
        }),
    }
}

fn terminal_environment() -> TerminalEnvironment {
    TerminalEnvironment {
        cwd: std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "/".into()),
        max_input_bytes: MAX_INPUT_BYTES,
        max_buffered_bytes: MAX_QUEUED_INPUT_BYTES,
        max_cols: usize::from(MAX_COLS),
        max_rows: usize::from(MAX_ROWS),
        scrollback: SCROLLBACK_ROWS,
    }
}

/// In-process implementation of the terminal-controller Remote transport.
///
/// The GPUI shell consumes the converted client model through this seam; process
/// ownership remains hidden behind the same environment/list/create/attach/input/close
/// contract that a remote Host transport uses. Attachments are stream generations:
/// they begin with a full styled snapshot and then consume ordered output/state events.
pub struct LocalTerminalRemote {
    manager: Arc<Mutex<TerminalManager>>,
}

impl LocalTerminalRemote {
    pub fn new(manager: Arc<Mutex<TerminalManager>>) -> Self {
        Self { manager }
    }

    fn terminal(&self, session: &str, id: &str) -> Result<Arc<NativeTerminal>, String> {
        self.manager
            .lock()
            .expect("terminal manager")
            .get(session, id)
            .ok_or_else(|| "missingTerminal".to_owned())
    }
}

#[async_trait::async_trait]
impl TerminalRemote for LocalTerminalRemote {
    async fn environment(
        &self,
        _session: &SessionId,
        cancellation: &CancelToken,
    ) -> Result<TerminalEnvironment, String> {
        if cancellation.is_aborted() {
            return Err("cancelled".into());
        }
        Ok(terminal_environment())
    }

    async fn shells(
        &self,
        _session: &SessionId,
        cancellation: &CancelToken,
    ) -> Result<Vec<WireTerminalShell>, String> {
        if cancellation.is_aborted() {
            return Err("cancelled".into());
        }
        Ok(discover_shells().iter().map(wire_shell).collect())
    }

    async fn list(&self, session: &SessionId) -> Result<Vec<WebTerminalInfo>, String> {
        Ok(self
            .manager
            .lock()
            .expect("terminal manager")
            .list(session)
            .iter()
            .map(terminal_info)
            .collect())
    }

    async fn create(
        &self,
        session: &SessionId,
        request: TerminalCreateRequest,
        cancellation: &CancelToken,
    ) -> Result<WebTerminalInfo, String> {
        if cancellation.is_aborted() {
            return Err("cancelled".into());
        }
        let id = self
            .manager
            .lock()
            .expect("terminal manager")
            .create_with_id(
                session,
                &request.id,
                request.shell_path.as_deref(),
                request.cols.min(usize::from(MAX_COLS)) as u16,
                request.rows.min(usize::from(MAX_ROWS)) as u16,
            )?;
        let terminal = self.terminal(session, &id)?;
        Ok(terminal_info(&terminal.snapshot()))
    }

    fn attach(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        cancellation: CancelToken,
    ) -> TerminalAttachmentStream {
        let (output_tx, output_rx) = tokio::sync::mpsc::unbounded_channel();
        let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel();
        let terminal = self.terminal(session, id);
        let events = self
            .manager
            .lock()
            .expect("terminal manager")
            .subscribe_events();
        let id = id.to_owned();

        if let Ok(terminal) = terminal.clone() {
            let snapshot = terminal.snapshot();
            let base_revision = snapshot.revision;
            let _ = output_tx.send(Ok(terminal_snapshot_frame(&snapshot)));

            let output_events = output_tx.clone();
            let output_cancellation = cancellation.clone();
            let stream_terminal = terminal.clone();
            let stream_id = id.clone();
            let _ = thread::Builder::new()
                .name(format!("dsh-terminal-stream-{id}"))
                .spawn(move || {
                    let mut sequence = base_revision;
                    while !output_cancellation.is_aborted() {
                        let event = match events.recv_timeout(std::time::Duration::from_millis(100))
                        {
                            Ok(event) => event,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        };
                        match event {
                            TerminalEvent::Output(event_id, data, revision)
                                if event_id == stream_id && revision > base_revision =>
                            {
                                sequence += 1;
                                let frame = TerminalFrame::Output {
                                    sequence,
                                    data: String::from_utf8_lossy(&data).into_owned(),
                                };
                                if output_events.send(Ok(frame)).is_err() {
                                    break;
                                }
                            }
                            TerminalEvent::State(event_id) if event_id == stream_id => {
                                let snapshot = stream_terminal.snapshot();
                                let frame = TerminalFrame::State {
                                    info: terminal_info(&snapshot),
                                    writable: false,
                                };
                                let _ = output_events.send(Ok(frame));
                                break;
                            }
                            _ => {}
                        }
                    }
                });

            let input_terminal = terminal;
            let _ = thread::Builder::new()
                .name(format!("dsh-terminal-uplink-{id}"))
                .spawn(move || {
                    while let Some(input) = input_rx.blocking_recv() {
                        if cancellation.is_aborted() {
                            break;
                        }
                        let (sequence, refusal) = match input {
                            TerminalInput::Write {
                                sequence,
                                data,
                                typed,
                            } => {
                                let state = input_terminal.snapshot().state;
                                let refusal = if state != ProcessState::Running {
                                    Some(dsh_api_terminal_controller::units::u004b::types::TerminalControlRefusal::NotRunning)
                                } else {
                                    None
                                };
                                if refusal.is_none() {
                                    let _ = input_terminal.write(&data, typed.unwrap_or(false));
                                }
                                (sequence, refusal)
                            }
                            TerminalInput::Resize {
                                sequence,
                                cols,
                                rows,
                            } => {
                                let state = input_terminal.snapshot().state;
                                let refusal = if state != ProcessState::Running {
                                    Some(dsh_api_terminal_controller::units::u004b::types::TerminalControlRefusal::NotRunning)
                                } else {
                                    None
                                };
                                if refusal.is_none() {
                                    let _ = input_terminal.resize(
                                        cols.min(usize::from(MAX_COLS)) as u16,
                                        rows.min(usize::from(MAX_ROWS)) as u16,
                                    );
                                }
                                (sequence, refusal)
                            }
                        };
                        if output_tx
                            .send(Ok(TerminalFrame::Ack { sequence, refusal }))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
        }

        TerminalAttachmentStream::new(output_rx, input_tx)
    }

    fn retain(
        &self,
        _session: &SessionId,
        _id: &WebTerminalId,
        cancellation: CancelToken,
    ) -> RemoteOutput<TerminalRetentionFrame> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        thread::spawn(move || {
            while !cancellation.is_aborted() {
                if sender.send(Ok(TerminalRetentionFrame::Retained)).is_err() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(250));
            }
        });
        receiver
    }

    fn watch(
        &self,
        session: &SessionId,
        cancellation: CancelToken,
    ) -> RemoteOutput<Vec<WebTerminalInfo>> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let manager = self.manager.clone();
        let session = session.to_owned();
        thread::spawn(move || {
            while !cancellation.is_aborted() {
                let list = manager
                    .lock()
                    .expect("terminal manager")
                    .list(&session)
                    .iter()
                    .map(terminal_info)
                    .collect::<Vec<_>>();
                if sender.send(Ok(list)).is_err() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(250));
            }
        });
        receiver
    }

    async fn rename(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        title: &str,
    ) -> Result<(), String> {
        let terminal = self.terminal(session, id)?;
        terminal.rename(title);
        Ok(())
    }

    async fn close(&self, session: &SessionId, id: &WebTerminalId) -> Result<(), String> {
        if self
            .manager
            .lock()
            .expect("terminal manager")
            .close(session, id)
        {
            Ok(())
        } else {
            Err("missingTerminal".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_parser(rows: u16, cols: u16, scrollback: usize) -> vt100::Parser<TitleCallback> {
        vt100::Parser::new_with_callbacks(
            NonZeroU16::new(rows).expect("rows"),
            NonZeroU16::new(cols).expect("cols"),
            scrollback,
            TitleCallback {
                title: Arc::new(Mutex::new(None)),
                theme: Arc::new(Mutex::new(TerminalTheme::default())),
            },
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
            dsh_api_terminal_controller::units::u004b::types::TerminalCellColor::Indexed {
                index: 1
            }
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
        let theme = parser.callbacks().theme.lock().expect("theme").clone();
        assert_eq!(theme.indexed.get(&1).map(String::as_str), Some("#ff0000"));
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
                let theme = parser.callbacks().theme.lock().expect("theme").clone();
                assert_eq!(
                    theme.indexed.get(&1).map(String::as_str),
                    Some(color.as_str()),
                    "{}",
                    case.name
                );
            }
        }
    }

    #[test]
    fn shell_discovery_has_unique_named_profiles() {
        let shells = discover_shells();
        if shells.is_empty() {
            return;
        }
        let mut kinds = std::collections::BTreeSet::new();
        for shell in &shells {
            assert!(!shell.path.is_empty());
            assert!(kinds.insert(shell_kind(&shell.path)));
        }
    }

    #[test]
    fn real_pty_accepts_input_output_resize_and_close() {
        if resolve_shell(None).is_err() {
            return;
        }
        let mut manager = TerminalManager::default();
        let id = manager
            .create("test-session", None, 80, 24)
            .expect("spawn shell");
        let terminal = manager.get("test-session", &id).expect("terminal");
        terminal
            .write("printf '__dsh_terminal_test__\\n'\r", true)
            .expect("write");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while std::time::Instant::now() < deadline {
            if terminal.snapshot().screen.contains("__dsh_terminal_test__") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(terminal.snapshot().screen.contains("__dsh_terminal_test__"));
        assert!(
            terminal.snapshot().input_bytes >= "printf '__dsh_terminal_test__\\n'\r".len() as u64
        );
        assert_eq!(
            terminal.snapshot().input_acknowledged_bytes,
            terminal.snapshot().input_bytes
        );
        assert!(terminal.snapshot().output_bytes > 0);
        terminal.resize(100, 30).expect("resize");
        let snapshot = terminal.snapshot();
        assert_eq!((snapshot.cols, snapshot.rows), (100, 30));
        assert!(manager.close("test-session", &id));
    }

    #[test]
    fn uplink_queue_is_byte_bounded_and_close_cancels_pending_input() {
        let queue = InputQueue::new();
        queue
            .push(&vec![b'x'; MAX_QUEUED_INPUT_BYTES])
            .expect("fill uplink");
        assert!(queue.push(b"y").is_err());
        queue.close();
        assert!(queue.pop().is_none());
        assert!(queue.push(b"z").is_err());
    }

    #[test]
    fn terminal_events_have_a_bounded_pending_queue() {
        let manager = TerminalManager::default();
        let mut accepted = 0;
        for index in 0..(MAX_PENDING_EVENTS * 2) {
            if manager
                .events_tx
                .send(TerminalEvent::Output(index.to_string(), Vec::new(), 0))
            {
                accepted += 1;
            }
        }
        assert_eq!(accepted, MAX_PENDING_EVENTS);
        assert_eq!(manager.drain_events().len(), MAX_PENDING_EVENTS);
    }

    #[cfg(unix)]
    #[test]
    fn close_escalates_and_kills_an_owned_terminal_descendant() {
        if resolve_shell(None).is_err() {
            return;
        }
        let mut manager = TerminalManager::default();
        let id = manager
            .create("test-session", None, 80, 24)
            .expect("spawn shell");
        let terminal = manager.get("test-session", &id).expect("terminal");
        terminal
            .write("sh -c 'trap \"\" HUP TERM; exec sleep 30' &\r", true)
            .expect("spawn descendant");
        let root = terminal.snapshot().pid.expect("terminal pid");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut descendants = Vec::new();
        while std::time::Instant::now() < deadline {
            descendants = descendant_pids(root);
            if !descendants.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(!descendants.is_empty());
        assert!(manager.close("test-session", &id));
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(TERMINAL_SHUTDOWN_TIMEOUT_MS + 1_500);
        while std::time::Instant::now() < deadline
            && descendants.iter().any(|pid| process_exists(*pid))
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(descendants.iter().all(|pid| !process_exists(*pid)));
    }
}
