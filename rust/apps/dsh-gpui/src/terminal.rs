//! Native user-terminal runtime wiring.
//!
//! This module is application integration glue over the real cross-platform
//! PTY provider and the `vt100` terminal emulator. It intentionally owns no
//! sidebar presentation; the shell maps snapshots into the terminal unit's
//! view-state contract.

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

pub const MAX_TERMINALS: usize = 8;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_COLS: u16 = 500;
pub const MAX_ROWS: u16 = 200;
pub const SCROLLBACK_ROWS: usize = 1000;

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
    pub screen: String,
    pub revision: u64,
    pub pid: Option<u32>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_hidden: bool,
}

#[derive(Clone, Debug)]
pub enum TerminalEvent {
    Output(String),
    State(String),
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
}

struct TitleCallback {
    title: Arc<Mutex<Option<String>>>,
}

impl vt100::Callbacks for TitleCallback {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        *self.title.lock().expect("terminal title") =
            Some(String::from_utf8_lossy(title).into_owned());
    }
}

pub struct NativeTerminal {
    shared: Arc<Mutex<SharedState>>,
    master: Arc<Mutex<Box<dyn MasterPty>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    killer: Arc<Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>>,
    pub id: String,
    pub shell: TerminalShell,
    pub cwd: String,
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
        events: Sender<TerminalEvent>,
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
        command.env("DSH_SESSION_ID", "gpui-local");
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
        let osc_title = Arc::new(Mutex::new(None));
        let rows_nz = NonZeroU16::new(rows.max(1)).expect("terminal rows");
        let cols_nz = NonZeroU16::new(cols.max(2)).expect("terminal cols");
        let parser = vt100::Parser::new_with_callbacks(
            rows_nz,
            cols_nz,
            SCROLLBACK_ROWS,
            TitleCallback {
                title: osc_title.clone(),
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
                                state.revision += 1;
                                drop(state);
                                let _ = events.send(TerminalEvent::Output(event_id.clone()));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|error| format!("start PTY reader: {error}"))?;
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
            writer: Arc::new(Mutex::new(writer)),
            killer: Arc::new(Mutex::new(killer)),
            id,
            shell,
            cwd: cwd.to_string_lossy().into_owned(),
        })
    }

    pub fn snapshot(&self) -> TerminalSnapshot {
        let state = self.shared.lock().expect("terminal state");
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
            origin: TerminalParty::User,
            control: TerminalParty::User,
            screen: state.parser.screen().contents(),
            revision: state.revision,
            pid: state.pid,
            cursor_row: state.parser.screen().cursor_position().0,
            cursor_col: state.parser.screen().cursor_position().1,
            cursor_hidden: state.parser.screen().hide_cursor(),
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
            // User terminals are user-controlled from creation. The control
            // transition matters for agent terminals when the agent surface is
            // wired; this facade deliberately keeps the transition point here.
        }
        let mut writer = self.writer.lock().expect("terminal writer");
        writer
            .write_all(data.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|error| error.to_string())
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

    pub fn close(&self) {
        if let Ok(mut killer) = self.killer.lock() {
            let _ = killer.kill();
        }
    }
}

pub struct TerminalManager {
    terminals: BTreeMap<String, Arc<NativeTerminal>>,
    next: u64,
    events_tx: Sender<TerminalEvent>,
    events_rx: Receiver<TerminalEvent>,
}

impl Default for TerminalManager {
    fn default() -> Self {
        let (events_tx, events_rx) = channel();
        Self {
            terminals: BTreeMap::new(),
            next: 0,
            events_tx,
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
        shell_path: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<String, String> {
        if self.terminals.len() >= MAX_TERMINALS {
            return Err("Session terminal limit reached".into());
        }
        let shell = resolve_shell(shell_path)?;
        let cwd = std::env::current_dir()
            .ok()
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        self.next += 1;
        let id = format!("terminal-{}", self.next);
        let terminal =
            NativeTerminal::spawn(id.clone(), shell, cwd, cols, rows, self.events_tx.clone())?;
        self.terminals.insert(id.clone(), Arc::new(terminal));
        Ok(id)
    }

    pub fn list(&self) -> Vec<TerminalSnapshot> {
        self.terminals
            .values()
            .map(|terminal| terminal.snapshot())
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Arc<NativeTerminal>> {
        self.terminals.get(id).cloned()
    }

    pub fn close(&mut self, id: &str) -> bool {
        let Some(terminal) = self.terminals.remove(id) else {
            return false;
        };
        terminal.close();
        true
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let id = manager.create(None, 80, 24).expect("spawn shell");
        let terminal = manager.get(&id).expect("terminal");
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
        terminal.resize(100, 30).expect("resize");
        let snapshot = terminal.snapshot();
        assert_eq!((snapshot.cols, snapshot.rows), (100, 30));
        assert!(manager.close(&id));
    }
}
